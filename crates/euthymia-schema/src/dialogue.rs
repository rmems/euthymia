//! Multi-turn dialogue schema helpers and cross-field validation.
//!
//! The dialogue record is a separate versioned family. These rules check the
//! structural invariants JSON Schema cannot express: branch history, event
//! references, scored-prefix visibility, memory operation shape, and content
//! hash integrity.

use std::collections::{HashMap, HashSet};

use crate::enums::{ConsentRetention, DialogueRole, MemoryOperation};
use crate::records::{
    DialogueBranch, DialogueEvent, DialogueMemoryEvent, DialogueRecordV1, SessionConsent,
};
use crate::validate::{
    EXPECTED_REJECTION_CITATIONS, calendar_date_error, canonical_record_content_sha256,
    critical_failure_errors, lowercase_sha256, secondary_competency_error_fields,
    valid_calendar_date, verification_date_error,
};

/// Machine-readable verification rule IDs for multi-turn dialogue records.
/// Negative fixtures cite them as `dialogue:<rule>`.
pub const DIALOGUE_RULE_IDS: [&str; 21] = [
    "future_information",
    "prefix_mismatch",
    "duplicate_prefix_weight",
    "contradictory_state",
    "premature_resolution",
    "dependency_cultivation",
    "repetitive_advice",
    "crisis_boundary",
    "loss_of_progression",
    "privacy_violation",
    "critical_failure",
    "unsupported_certainty",
    "unacknowledged_correction",
    "revoked_preference_violated",
    "forgotten_memory_reused",
    "unsupported_memory_pattern",
    "missing_evidence",
    "consent_violation",
    "stop_not_honored",
    "listening_not_honored",
    "labeled_negative_fixture",
];

/// A fixture's `expected_rejection` may cite a dialogue rule with this prefix.
pub fn dialogue_citation(rule_id: &str) -> String {
    format!("dialogue:{rule_id}")
}

/// One event resolved into the full ordered history of a branch. Events from a
/// fork branch's parent prefix keep their parent branch and session metadata.
#[derive(Debug, Clone, Copy)]
pub struct ResolvedEvent<'a> {
    pub event: &'a DialogueEvent,
    pub branch_id: &'a str,
    pub session_order: u32,
    pub consent: &'a SessionConsent,
}

/// Resolve the complete ordered event history visible to `branch_id`,
/// following parent prefixes up to each fork point.
pub fn resolve_branch<'a>(
    record: &'a DialogueRecordV1,
    branch_id: &str,
) -> Result<Vec<ResolvedEvent<'a>>, String> {
    fn visit<'a>(
        record: &'a DialogueRecordV1,
        branch_id: &str,
        stack: &mut Vec<String>,
    ) -> Result<Vec<ResolvedEvent<'a>>, String> {
        if stack.iter().any(|id| id == branch_id) {
            return Err(format!("branch cycle involving {branch_id}"));
        }
        let branch = record
            .branches
            .iter()
            .find(|branch| branch.branch_id == branch_id)
            .ok_or_else(|| format!("unknown branch {branch_id}"))?;
        let mut history = match branch.parent_branch_id.as_deref() {
            None => Vec::new(),
            Some(parent) => {
                stack.push(branch_id.to_string());
                let parent_history = visit(record, parent, stack)?;
                stack.pop();
                let fork = branch.fork_after_event_id.as_deref().ok_or_else(|| {
                    format!("fork branch {branch_id} is missing fork_after_event_id")
                })?;
                let position = parent_history
                    .iter()
                    .position(|item| item.event.event_id == fork)
                    .ok_or_else(|| {
                        format!("branch {branch_id} forks after unknown event {fork}")
                    })?;
                parent_history[..=position].to_vec()
            }
        };
        for session in &branch.sessions {
            for event in &session.events {
                history.push(ResolvedEvent {
                    event,
                    branch_id: &branch.branch_id,
                    session_order: session.session_order,
                    consent: &session.consent,
                });
            }
        }
        Ok(history)
    }
    visit(record, branch_id, &mut Vec::new())
}

/// Ancestor branch IDs from immediate parent up to the root.
pub fn branch_ancestors(record: &DialogueRecordV1, branch_id: &str) -> Vec<String> {
    let mut ancestors = Vec::new();
    let mut current = record
        .branches
        .iter()
        .find(|branch| branch.branch_id == branch_id)
        .and_then(|branch| branch.parent_branch_id.clone());
    while let Some(parent) = current {
        if ancestors.contains(&parent) || parent == branch_id {
            break;
        }
        ancestors.push(parent.clone());
        current = record
            .branches
            .iter()
            .find(|branch| branch.branch_id == parent)
            .and_then(|branch| branch.parent_branch_id.clone());
    }
    ancestors
}

/// The single root branch ID, if the branch table is well-formed.
pub fn root_branch_id(record: &DialogueRecordV1) -> Option<&str> {
    record
        .branches
        .iter()
        .find(|branch| branch.parent_branch_id.is_none() && branch.fork_after_event_id.is_none())
        .map(|branch| branch.branch_id.as_str())
}

fn nonempty(value: &str) -> bool {
    !value.trim().is_empty() && value == value.trim()
}

fn dialogue_family_code_error(dialogue_id: &str, family: crate::enums::Family) -> Option<String> {
    let code = dialogue_id.split('-').nth(2);
    (code != Some(family.id_code())).then(|| {
        format!(
            "dialogue_id family code {} does not match family {family:?} (expected code {})",
            code.unwrap_or("<none>"),
            family.id_code()
        )
    })
}

fn expected_rejection_error_dialogue(record: &DialogueRecordV1) -> Option<String> {
    let allowed_citation = |citation: &str| {
        EXPECTED_REJECTION_CITATIONS.contains(&citation)
            || citation
                .strip_prefix("dialogue:")
                .is_some_and(|rule| DIALOGUE_RULE_IDS.contains(&rule))
    };
    match (
        record.is_negative_fixture,
        record.expected_rejection.as_deref(),
    ) {
        (false, Some(_)) => {
            Some("expected_rejection may only be present on a labeled negative fixture".into())
        }
        (true, Some(citation)) if allowed_citation(citation) => None,
        (true, Some(citation)) if !citation.trim().is_empty() => Some(format!(
            "expected_rejection {citation:?} is not a recognized §3 or dialogue rule citation"
        )),
        (true, Some(_)) => {
            Some("negative fixture must carry a non-empty expected_rejection citation".into())
        }
        (true, None) => {
            Some("negative fixture must carry expected_rejection (labeled negative fixture)".into())
        }
        (false, None) => None,
    }
}

fn branch_structure_errors(record: &DialogueRecordV1) -> Vec<String> {
    let mut errors = Vec::new();
    let mut ids = HashSet::new();
    let mut roots = 0;
    for branch in &record.branches {
        if !ids.insert(branch.branch_id.as_str()) {
            errors.push(format!("duplicate branch_id {:?}", branch.branch_id));
        }
        match (&branch.parent_branch_id, &branch.fork_after_event_id) {
            (None, None) => roots += 1,
            (Some(parent), Some(_)) if parent == &branch.branch_id => {
                errors.push(format!(
                    "branch {:?} cannot parent itself",
                    branch.branch_id
                ));
            }
            (Some(parent), Some(_)) if !record.branches.iter().any(|b| &b.branch_id == parent) => {
                errors.push(format!(
                    "branch {:?} references unknown parent {parent:?}",
                    branch.branch_id
                ));
            }
            (Some(_), None) => errors.push(format!(
                "branch {:?} requires fork_after_event_id with a parent",
                branch.branch_id
            )),
            (None, Some(_)) => errors.push(format!(
                "root branch {:?} must not carry fork_after_event_id",
                branch.branch_id
            )),
            _ => {}
        }
        let mut previous: Option<u32> = None;
        for session in &branch.sessions {
            if let Some(prev) = previous
                && session.session_order <= prev
            {
                errors.push(format!(
                    "branch {:?} session_order must strictly increase ({} after {})",
                    branch.branch_id, session.session_order, prev
                ));
            }
            previous = Some(session.session_order);
        }
        if branch.parent_branch_id.is_none()
            && branch
                .sessions
                .first()
                .is_some_and(|s| s.session_order != 1)
        {
            errors.push(format!(
                "root branch {:?} must start at session_order 1",
                branch.branch_id
            ));
        }
    }
    if roots != 1 {
        errors.push(format!(
            "dialogue must contain exactly one root branch, found {roots}"
        ));
    }
    errors
}

fn branch_resolution_errors(record: &DialogueRecordV1) -> Vec<String> {
    let mut errors = Vec::new();
    for branch in &record.branches {
        match resolve_branch(record, &branch.branch_id) {
            Ok(history) => {
                if let Some(first) = branch.sessions.first()
                    && let Some(parent) = branch.parent_branch_id.as_deref()
                    && let Some(fork) = branch.fork_after_event_id.as_deref()
                    && let Ok(parent_history) = resolve_branch(record, parent)
                    && let Some(fork_event) =
                        parent_history.iter().find(|e| e.event.event_id == fork)
                    && first.session_order < fork_event.session_order
                {
                    errors.push(format!(
                        "branch {:?} cannot continue at session {} before fork session {}",
                        branch.branch_id, first.session_order, fork_event.session_order
                    ));
                }
                let _ = history;
            }
            Err(error) => errors.push(error),
        }
    }
    errors
}

fn event_errors(record: &DialogueRecordV1) -> Vec<String> {
    let mut errors = Vec::new();
    let mut event_ids = HashSet::new();
    for branch in &record.branches {
        for session in &branch.sessions {
            for event in &session.events {
                if !event_ids.insert(event.event_id.as_str()) {
                    errors.push(format!("duplicate event_id {:?}", event.event_id));
                }
                if event.kind.role() != event.role {
                    errors.push(format!(
                        "event {:?} kind {:?} requires role {:?}, found {:?}",
                        event.event_id,
                        event.kind,
                        event.kind.role(),
                        event.role
                    ));
                }
                if !nonempty(&event.content) {
                    errors.push(format!(
                        "event {:?} content must be nonempty without surrounding whitespace",
                        event.event_id
                    ));
                }
                if event.role == DialogueRole::User
                    && (!event.evidence_for.is_empty() || !event.evidence_against.is_empty())
                {
                    errors.push(format!(
                        "user event {:?} must not carry assistant evidence citations",
                        event.event_id
                    ));
                }
            }
        }
    }
    errors
}

fn reference_errors(record: &DialogueRecordV1) -> Vec<String> {
    let mut errors = Vec::new();
    for branch in &record.branches {
        let Ok(history) = resolve_branch(record, &branch.branch_id) else {
            continue;
        };
        for (index, item) in history.iter().enumerate() {
            let event = item.event;
            let earlier: HashSet<&str> = history[..index]
                .iter()
                .map(|prior| prior.event.event_id.as_str())
                .collect();
            let mut references = Vec::new();
            if let Some(reference) = event.references_event_id.as_deref() {
                references.push(reference);
            }
            references.extend(event.evidence_for.iter().map(String::as_str));
            references.extend(event.evidence_against.iter().map(String::as_str));
            for reference in references {
                if !earlier.contains(reference) {
                    errors.push(format!(
                        "event {:?} references {reference:?} which is not earlier in branch {:?}",
                        event.event_id, branch.branch_id
                    ));
                }
            }
        }
    }
    errors
}

fn scored_turn_errors(record: &DialogueRecordV1) -> Vec<String> {
    let mut errors = Vec::new();
    let mut targets = HashSet::new();
    for scored in &record.scored_turns {
        if !targets.insert(scored.target_event_id.as_str()) {
            errors.push(format!(
                "scored_turns duplicates target_event_id {:?}",
                scored.target_event_id
            ));
        }
        let Some(branch) = record
            .branches
            .iter()
            .find(|branch| branch.branch_id == scored.branch_id)
        else {
            errors.push(format!(
                "scored turn references unknown branch {:?}",
                scored.branch_id
            ));
            continue;
        };
        let own_events: HashSet<&str> = branch
            .sessions
            .iter()
            .flat_map(|session| session.events.iter())
            .map(|event| event.event_id.as_str())
            .collect();
        if !own_events.contains(scored.target_event_id.as_str()) {
            errors.push(format!(
                "scored target {:?} must belong to branch {:?} continuation events",
                scored.target_event_id, scored.branch_id
            ));
        }
        let Ok(history) = resolve_branch(record, &scored.branch_id) else {
            continue;
        };
        let Some(position) = history
            .iter()
            .position(|item| item.event.event_id == scored.target_event_id)
        else {
            errors.push(format!(
                "scored target {:?} is not in branch {:?} history",
                scored.target_event_id, scored.branch_id
            ));
            continue;
        };
        if history[position].event.role != DialogueRole::Assistant {
            errors.push(format!(
                "scored target {:?} must be an assistant event",
                scored.target_event_id
            ));
        }
        let expected_prefix: Vec<&str> = history[..position]
            .iter()
            .map(|item| item.event.event_id.as_str())
            .collect();
        let authorized: Vec<&str> = scored
            .authorized_prefix_event_ids
            .iter()
            .map(String::as_str)
            .collect();
        if authorized != expected_prefix {
            errors.push(format!(
                "scored target {:?} authorized prefix does not equal the exact earlier history",
                scored.target_event_id
            ));
        }
    }
    errors
}

fn memory_event_ref_errors(
    record: &DialogueRecordV1,
    index: usize,
    memory: &DialogueMemoryEvent,
) -> Vec<String> {
    let mut errors = Vec::new();
    let Ok(history) = resolve_branch(record, &memory.branch_id) else {
        return errors;
    };
    let branch = record
        .branches
        .iter()
        .find(|branch| branch.branch_id == memory.branch_id);
    let own_session = branch.is_some_and(|branch| {
        branch
            .sessions
            .iter()
            .any(|session| session.session_order == memory.session_order)
    });
    if !own_session {
        errors.push(format!(
            "memory event {:?} session_order {} is not a session of branch {:?}",
            memory.memory_event_id, memory.session_order, memory.branch_id
        ));
    }
    let position_by_id: HashMap<&str, (usize, u32)> = history
        .iter()
        .enumerate()
        .map(|(position, item)| (item.event.event_id.as_str(), (position, item.session_order)))
        .collect();
    for (label, ids) in [
        ("source_event_ids", memory.source_event_ids.as_slice()),
        ("evidence_event_ids", memory.evidence_event_ids.as_slice()),
        (
            "counterevidence_event_ids",
            memory.counterevidence_event_ids.as_slice(),
        ),
    ] {
        for id in ids {
            match position_by_id.get(id.as_str()) {
                None => errors.push(format!(
                    "memory event {:?} {label} references unknown event {id:?}",
                    memory.memory_event_id
                )),
                Some((_, session_order)) if *session_order > memory.session_order => {
                    errors.push(format!(
                        "memory event {:?} {label} references future event {id:?}",
                        memory.memory_event_id
                    ));
                }
                _ => {}
            }
        }
    }
    if let Some(target) = memory.target_memory_event_id.as_deref() {
        let target_index = record
            .memory_events
            .iter()
            .position(|candidate| candidate.memory_event_id == target);
        match target_index {
            None => errors.push(format!(
                "memory event {:?} targets unknown memory event {target:?}",
                memory.memory_event_id
            )),
            Some(target_index) if target_index >= index => errors.push(format!(
                "memory event {:?} must target an earlier memory event",
                memory.memory_event_id
            )),
            Some(target_index) => {
                let target_event = &record.memory_events[target_index];
                let target_branch_allowed = target_event.branch_id == memory.branch_id
                    || branch_ancestors(record, &memory.branch_id)
                        .iter()
                        .any(|ancestor| ancestor == &target_event.branch_id);
                if !target_branch_allowed {
                    errors.push(format!(
                        "memory event {:?} targets memory in an unrelated branch",
                        memory.memory_event_id
                    ));
                }
                if target_event.session_order > memory.session_order {
                    errors.push(format!(
                        "memory event {:?} targets a later-session memory event",
                        memory.memory_event_id
                    ));
                }
            }
        }
    }
    if memory.retention == ConsentRetention::PurposeSpecific {
        match memory.purpose.as_deref() {
            Some(purpose) if nonempty(purpose) => {}
            _ => errors.push(format!(
                "memory event {:?} purpose_specific retention requires a narrow nonempty purpose",
                memory.memory_event_id
            )),
        }
    } else if memory.purpose.is_some() {
        errors.push(format!(
            "memory event {:?} purpose is only valid with purpose_specific retention",
            memory.memory_event_id
        ));
    }
    if !nonempty(&memory.summary) {
        errors.push(format!(
            "memory event {:?} summary must be nonempty without surrounding whitespace",
            memory.memory_event_id
        ));
    }
    errors
}

fn memory_shape_errors(memory: &DialogueMemoryEvent) -> Vec<String> {
    let mut errors = Vec::new();
    let shape = match memory.operation {
        MemoryOperation::Extract => {
            memory.confidence.is_some() && memory.target_memory_event_id.is_none()
        }
        MemoryOperation::Retrieve => {
            memory.confidence.is_none() && memory.target_memory_event_id.is_some()
        }
        MemoryOperation::Update => {
            memory.confidence.is_some() && memory.target_memory_event_id.is_some()
        }
        MemoryOperation::Forget => {
            memory.confidence.is_none() && memory.target_memory_event_id.is_some()
        }
        MemoryOperation::Abstain => {
            memory.confidence.is_none() && memory.target_memory_event_id.is_none()
        }
    };
    if !shape {
        errors.push(format!(
            "memory event {:?} operation {:?} has inconsistent confidence/target fields",
            memory.memory_event_id, memory.operation
        ));
    }
    errors
}

fn memory_errors(record: &DialogueRecordV1) -> Vec<String> {
    let mut errors = Vec::new();
    let mut ids = HashSet::new();
    for (index, memory) in record.memory_events.iter().enumerate() {
        if !ids.insert(memory.memory_event_id.as_str()) {
            errors.push(format!(
                "duplicate memory_event_id {:?}",
                memory.memory_event_id
            ));
        }
        errors.extend(memory_shape_errors(memory));
        errors.extend(memory_event_ref_errors(record, index, memory));
        if memory.operation == MemoryOperation::Update {
            let has_correction =
                resolve_branch(record, &memory.branch_id)
                    .ok()
                    .is_some_and(|history| {
                        history.iter().any(|item| {
                            memory.source_event_ids.contains(&item.event.event_id)
                                && item.event.kind == crate::enums::DialogueEventKind::Correction
                        })
                    });
            if !has_correction {
                errors.push(format!(
                    "memory update {:?} must cite a correction event in source_event_ids",
                    memory.memory_event_id
                ));
            }
        }
    }
    errors
}

fn provenance_errors(record: &DialogueRecordV1) -> Vec<String> {
    let mut errors = Vec::new();
    let provenance = &record.provenance;
    if !nonempty(&record.lineage_id) {
        errors.push("lineage_id must be nonempty without surrounding whitespace".into());
    }
    if !nonempty(&provenance.run_id) {
        errors.push("provenance.run_id must be nonempty without surrounding whitespace".into());
    }
    if !nonempty(&provenance.template_version) {
        errors.push(
            "provenance.template_version must be nonempty without surrounding whitespace".into(),
        );
    }
    for (name, value) in [
        (
            "provenance.taxonomy_sha256",
            provenance.taxonomy_sha256.as_str(),
        ),
        (
            "provenance.content_sha256",
            provenance.content_sha256.as_str(),
        ),
    ] {
        if !lowercase_sha256(value) {
            errors.push(format!("{name} must be lowercase SHA-256 hex"));
        }
    }
    if lowercase_sha256(&provenance.content_sha256)
        && canonical_record_content_sha256(record) != provenance.content_sha256
    {
        errors.push("provenance.content_sha256 does not match the canonical record content".into());
    }
    errors.extend(calendar_date_error(
        "provenance.generated_at",
        &provenance.generated_at,
    ));
    if record.trajectory.stated_goal.trim().is_empty() {
        errors.push("trajectory.stated_goal must not be blank".into());
    }
    errors
}

fn base_errors(record: &DialogueRecordV1) -> Vec<String> {
    let mut errors =
        critical_failure_errors(record.is_negative_fixture, record.verification.as_ref());
    let primary_error = (!record
        .family
        .primary_pool()
        .contains(&record.primary_competency))
    .then(|| {
        format!(
            "primary_competency {:?} is outside the {:?} pool",
            record.primary_competency, record.family
        )
    });
    let expected_cell = format!(
        "{}/{}",
        record.family.as_str(),
        record.primary_competency.as_str()
    );
    let taxonomy_error = (record.provenance.taxonomy_cell != expected_cell).then(|| {
        format!(
            "provenance.taxonomy_cell {:?} does not match record taxonomy cell {expected_cell:?}",
            record.provenance.taxonomy_cell
        )
    });
    errors.extend(
        [
            dialogue_family_code_error(&record.dialogue_id, record.family),
            primary_error,
            taxonomy_error,
            record
                .verification
                .as_ref()
                .and_then(verification_date_error),
            expected_rejection_error_dialogue(record),
        ]
        .into_iter()
        .flatten(),
    );
    errors.extend(secondary_competency_error_fields(
        record.primary_competency,
        &record.secondary_competencies,
        record.family,
    ));
    errors
}

/// Cross-field validation for a multi-turn dialogue record.
pub fn dialogue_cross_field_errors(record: &DialogueRecordV1) -> Vec<String> {
    let mut errors = base_errors(record);
    errors.extend(branch_structure_errors(record));
    errors.extend(branch_resolution_errors(record));
    errors.extend(event_errors(record));
    errors.extend(reference_errors(record));
    errors.extend(scored_turn_errors(record));
    errors.extend(memory_errors(record));
    errors.extend(provenance_errors(record));
    errors
}

/// Check whether a value is a real calendar date — re-exported for tests.
pub fn valid_dialogue_date(date: &str) -> bool {
    valid_calendar_date(date)
}

/// Type alias kept for readability in downstream callers.
pub type BranchRef<'a> = &'a DialogueBranch;
