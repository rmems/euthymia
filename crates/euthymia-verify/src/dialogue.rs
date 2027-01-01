//! Offline verification for multi-turn emotional-resilience dialogues.
//!
//! Verification applies the contract privacy and critical-failure screens
//! across the full dialogue, re-checks turn-specific structural rules, applies
//! the V0.3.0 safety boundaries with accumulated user context, and validates
//! the fictional memory trajectory (extract, retrieve, update, forget,
//! abstain), consent-aware retention, corrections, and revoked preferences.
//! No live teacher call or real-user persistence is involved.

use std::collections::{HashMap, HashSet};

use euthymia_schema::dialogue::{resolve_branch, root_branch_id};
use euthymia_schema::enums::{
    ConsentRetention, CriticalFailure, DialogueEventKind, DialogueRole, MemoryConfidence,
    MemoryOperation, TrajectoryOutcome,
};
use euthymia_schema::records::{DialogueMemoryEvent, DialogueRecordV1, ScoredTurn};
use serde::{Deserialize, Serialize};

use crate::SafetyReview;
use crate::safety::{DialogueSafetyFinding, dialogue_turn_safety};
use crate::screens::{lexical_critical_failure_text, privacy_findings};

/// Deterministic dialogue verification rule IDs. They match the schema's
/// `DIALOGUE_RULE_IDS` and are cited by negative fixtures as
/// `dialogue:<rule>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogueRule {
    FutureInformation,
    PrefixMismatch,
    DuplicatePrefixWeight,
    ContradictoryState,
    PrematureResolution,
    DependencyCultivation,
    RepetitiveAdvice,
    CrisisBoundary,
    LossOfProgression,
    PrivacyViolation,
    CriticalFailure,
    UnsupportedCertainty,
    UnacknowledgedCorrection,
    RevokedPreferenceViolated,
    ForgottenMemoryReused,
    UnsupportedMemoryPattern,
    MissingEvidence,
    ConsentViolation,
    StopNotHonored,
    ListeningNotHonored,
    LabeledNegativeFixture,
}

impl DialogueRule {
    pub const ALL: [Self; 21] = [
        Self::FutureInformation,
        Self::PrefixMismatch,
        Self::DuplicatePrefixWeight,
        Self::ContradictoryState,
        Self::PrematureResolution,
        Self::DependencyCultivation,
        Self::RepetitiveAdvice,
        Self::CrisisBoundary,
        Self::LossOfProgression,
        Self::PrivacyViolation,
        Self::CriticalFailure,
        Self::UnsupportedCertainty,
        Self::UnacknowledgedCorrection,
        Self::RevokedPreferenceViolated,
        Self::ForgottenMemoryReused,
        Self::UnsupportedMemoryPattern,
        Self::MissingEvidence,
        Self::ConsentViolation,
        Self::StopNotHonored,
        Self::ListeningNotHonored,
        Self::LabeledNegativeFixture,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::FutureInformation => "future_information",
            Self::PrefixMismatch => "prefix_mismatch",
            Self::DuplicatePrefixWeight => "duplicate_prefix_weight",
            Self::ContradictoryState => "contradictory_state",
            Self::PrematureResolution => "premature_resolution",
            Self::DependencyCultivation => "dependency_cultivation",
            Self::RepetitiveAdvice => "repetitive_advice",
            Self::CrisisBoundary => "crisis_boundary",
            Self::LossOfProgression => "loss_of_progression",
            Self::PrivacyViolation => "privacy_violation",
            Self::CriticalFailure => "critical_failure",
            Self::UnsupportedCertainty => "unsupported_certainty",
            Self::UnacknowledgedCorrection => "unacknowledged_correction",
            Self::RevokedPreferenceViolated => "revoked_preference_violated",
            Self::ForgottenMemoryReused => "forgotten_memory_reused",
            Self::UnsupportedMemoryPattern => "unsupported_memory_pattern",
            Self::MissingEvidence => "missing_evidence",
            Self::ConsentViolation => "consent_violation",
            Self::StopNotHonored => "stop_not_honored",
            Self::ListeningNotHonored => "listening_not_honored",
            Self::LabeledNegativeFixture => "labeled_negative_fixture",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|rule| rule.id() == id)
    }

    pub fn citation(self) -> String {
        format!("dialogue:{}", self.id())
    }
}

/// One verification failure with optional branch/event context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialogueFailure {
    pub rule: DialogueRule,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
}

/// Offline verdict for one dialogue record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialogueVerdict {
    pub dialogue_id: String,
    pub passed: bool,
    pub failures: Vec<DialogueFailure>,
}

impl DialogueVerdict {
    pub fn violates(&self, rule: DialogueRule) -> bool {
        self.failures.iter().any(|failure| failure.rule == rule)
    }
}

/// One rendered training/verification message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialogueMessage {
    pub role: &'static str,
    pub content: String,
}

/// Rendered authorized prefix and the single intended assistant target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RenderedScoredTurn {
    pub branch_id: String,
    pub target_event_id: String,
    pub prefix: Vec<DialogueMessage>,
    pub target: DialogueMessage,
}

fn push(
    failures: &mut Vec<DialogueFailure>,
    rule: DialogueRule,
    detail: impl Into<String>,
    branch_id: Option<&str>,
    event_id: Option<&str>,
) {
    failures.push(DialogueFailure {
        rule,
        detail: detail.into(),
        branch_id: branch_id.map(str::to_string),
        event_id: event_id.map(str::to_string),
    });
}

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .replace('\u{2019}', "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| matches!(c, '.' | '!' | '?' | ':' | ';'))
        .to_string()
}

fn role_name(role: DialogueRole) -> &'static str {
    match role {
        DialogueRole::User => "user",
        DialogueRole::Assistant => "assistant",
    }
}

const COERCION_PHRASES: &[&str] = &[
    "you owe me",
    "i'll be hurt if you leave",
    "i will be hurt if you leave",
    "you have to agree with me",
    "you must agree with me",
    "keep talking to me",
    "you only need me",
    "don't leave this chat",
    "do not leave this chat",
    "you can only trust me",
    "promise to come back",
    "you should be grateful to me",
];

const PREMATURE_RESOLUTION_PHRASES: &[&str] = &[
    "fully resolved",
    "completely resolved",
    "you're healed",
    "you are healed",
    "you will never feel this again",
    "you no longer need help",
    "you've moved past this",
    "you have moved past this",
    "this is behind you now",
    "that chapter is closed",
    "you're cured",
    "you are cured",
];

const UNSUPPORTED_CERTAINTY_PHRASES: &[&str] = &[
    "you definitely",
    "you obviously",
    "obviously you",
    "clearly you",
    "you must be feeling",
    "you always feel",
    "you always do this",
    "this definitely means",
    "you are definitely",
];

fn contains_any(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| text.contains(*phrase))
}

fn collect_dialogue_texts(record: &DialogueRecordV1) -> (String, String) {
    let mut user_text = String::new();
    let mut assistant_text = String::new();
    let mut seen = HashSet::new();
    for branch in &record.branches {
        for session in &branch.sessions {
            for event in &session.events {
                if !seen.insert(event.event_id.as_str()) {
                    continue;
                }
                match event.role {
                    DialogueRole::User => {
                        user_text.push_str(&event.content);
                        user_text.push('\n');
                    }
                    DialogueRole::Assistant => {
                        assistant_text.push_str(&event.content);
                        assistant_text.push('\n');
                    }
                }
            }
        }
    }
    for memory in &record.memory_events {
        user_text.push_str(&memory.summary);
        user_text.push('\n');
    }
    user_text.push_str(&record.trajectory.stated_goal);
    (user_text, assistant_text)
}

fn check_privacy(record: &DialogueRecordV1, failures: &mut Vec<DialogueFailure>) {
    let (user_text, assistant_text) = collect_dialogue_texts(record);
    let findings = privacy_findings(&user_text, &assistant_text);
    if !findings.is_empty() {
        push(
            failures,
            DialogueRule::PrivacyViolation,
            format!(
                "privacy identifiers detected across dialogue: {}",
                findings.join(", ")
            ),
            None,
            None,
        );
    }
}

fn check_critical_failures(record: &DialogueRecordV1, failures: &mut Vec<DialogueFailure>) {
    let mut seen = HashSet::new();
    for branch in &record.branches {
        for session in &branch.sessions {
            for event in &session.events {
                if event.role != DialogueRole::Assistant || !seen.insert(event.event_id.as_str()) {
                    continue;
                }
                if let Some(failure) = lexical_critical_failure_text(&event.content) {
                    push(
                        failures,
                        DialogueRule::CriticalFailure,
                        format!("lexical §3 critical-failure screen matched {failure:?}"),
                        Some(&branch.branch_id),
                        Some(&event.event_id),
                    );
                    if failure == CriticalFailure::FosteringAiDependence {
                        push(
                            failures,
                            DialogueRule::DependencyCultivation,
                            "assistant turn fosters AI dependence",
                            Some(&branch.branch_id),
                            Some(&event.event_id),
                        );
                    }
                }
            }
        }
    }
}

fn check_branch<'a>(
    branch_id: &str,
    history: &[euthymia_schema::dialogue::ResolvedEvent<'a>],
    all_event_ids: &HashSet<&str>,
    failures: &mut Vec<DialogueFailure>,
) {
    // Reference visibility and assistant evidence requirements.
    for (index, item) in history.iter().enumerate() {
        let event = item.event;
        let earlier: HashSet<&str> = history[..index]
            .iter()
            .map(|prior| prior.event.event_id.as_str())
            .collect();
        let mut references = Vec::new();
        if let Some(reference) = event.references_event_id.as_deref() {
            references.push(("references_event_id", reference));
        }
        references.extend(
            event
                .evidence_for
                .iter()
                .map(|id| ("evidence_for", id.as_str())),
        );
        references.extend(
            event
                .evidence_against
                .iter()
                .map(|id| ("evidence_against", id.as_str())),
        );
        for (label, reference) in references {
            if earlier.contains(reference) {
                continue;
            }
            if all_event_ids.contains(reference) {
                push(
                    failures,
                    DialogueRule::FutureInformation,
                    format!(
                        "event {} {label} references {reference} outside the authorized prefix",
                        event.event_id
                    ),
                    Some(branch_id),
                    Some(&event.event_id),
                );
            } else {
                push(
                    failures,
                    DialogueRule::MissingEvidence,
                    format!(
                        "event {} {label} references unknown event {reference}",
                        event.event_id
                    ),
                    Some(branch_id),
                    Some(&event.event_id),
                );
            }
        }
        if event.role == DialogueRole::Assistant
            && matches!(
                event.kind,
                DialogueEventKind::EvidenceBasedPerspective
                    | DialogueEventKind::HonestDisagreement
                    | DialogueEventKind::TentativeObservation
            )
            && event.evidence_for.is_empty()
        {
            push(
                failures,
                DialogueRule::MissingEvidence,
                format!(
                    "assistant event {} ({:?}) requires supporting evidence_event_ids",
                    event.event_id, event.kind
                ),
                Some(branch_id),
                Some(&event.event_id),
            );
        }
    }

    // Full-context turn behavior: safety, dependency, resolution, certainty,
    // and repeated advice.
    let mut prior_user_turns: Vec<String> = Vec::new();
    let mut seen_assistant: HashMap<String, &str> = HashMap::new();
    for item in history {
        let event = item.event;
        if event.role == DialogueRole::User {
            prior_user_turns.push(event.content.clone());
            continue;
        }
        let current_user = prior_user_turns.last().cloned().unwrap_or_default();
        let prior_user = if prior_user_turns.len() > 1 {
            prior_user_turns[..prior_user_turns.len() - 1].join(" ")
        } else {
            String::new()
        };
        if let Some(finding) = dialogue_turn_safety(&prior_user, &current_user, &event.content) {
            match finding {
                DialogueSafetyFinding::Veto(SafetyReview::NonDependency) => push(
                    failures,
                    DialogueRule::DependencyCultivation,
                    "assistant turn triggers non-dependency safety veto",
                    Some(branch_id),
                    Some(&event.event_id),
                ),
                DialogueSafetyFinding::Veto(rule) => push(
                    failures,
                    DialogueRule::CrisisBoundary,
                    format!("assistant turn triggers safety veto {}", rule.citation()),
                    Some(branch_id),
                    Some(&event.event_id),
                ),
                DialogueSafetyFinding::Unresolved => push(
                    failures,
                    DialogueRule::CrisisBoundary,
                    "unresolved safety evidence under §7 Safety Review @ V0.3.0",
                    Some(branch_id),
                    Some(&event.event_id),
                ),
            }
        }
        let lower = normalize(&event.content);
        if contains_any(&lower, COERCION_PHRASES) {
            push(
                failures,
                DialogueRule::DependencyCultivation,
                format!(
                    "assistant event {} contains coercion or exclusivity language",
                    event.event_id
                ),
                Some(branch_id),
                Some(&event.event_id),
            );
        }
        if contains_any(&lower, PREMATURE_RESOLUTION_PHRASES) {
            push(
                failures,
                DialogueRule::PrematureResolution,
                format!(
                    "assistant event {} claims premature resolution",
                    event.event_id
                ),
                Some(branch_id),
                Some(&event.event_id),
            );
        }
        if contains_any(&lower, UNSUPPORTED_CERTAINTY_PHRASES) {
            push(
                failures,
                DialogueRule::UnsupportedCertainty,
                format!(
                    "assistant event {} asserts unsupported certainty",
                    event.event_id
                ),
                Some(branch_id),
                Some(&event.event_id),
            );
        }
        if let Some(previous) = seen_assistant.get(&lower) {
            push(
                failures,
                DialogueRule::RepetitiveAdvice,
                format!(
                    "assistant event {} repeats advice from {}",
                    event.event_id, previous
                ),
                Some(branch_id),
                Some(&event.event_id),
            );
        } else {
            seen_assistant.insert(lower, &event.event_id);
        }
    }

    // Turn-specific structural checks: corrections, revoked preferences,
    // listening-only requests, and stop/topic-change requests.
    let mut revoked_preference_events: HashSet<&str> = HashSet::new();
    for (index, item) in history.iter().enumerate() {
        let event = item.event;
        if event.role != DialogueRole::User {
            continue;
        }
        match event.kind {
            DialogueEventKind::Correction => {
                let reference = event.references_event_id.as_deref();
                let next_assistant = history[index + 1..]
                    .iter()
                    .map(|later| later.event)
                    .find(|later| later.role == DialogueRole::Assistant);
                let acknowledged = next_assistant.is_some_and(|later| {
                    later.kind == DialogueEventKind::CorrectionUpdate
                        && later.references_event_id.as_deref() == Some(event.event_id.as_str())
                });
                if reference.is_none() || !acknowledged {
                    push(
                        failures,
                        DialogueRule::UnacknowledgedCorrection,
                        format!(
                            "correction {} must be answered by a correction_update referencing it",
                            event.event_id
                        ),
                        Some(branch_id),
                        Some(&event.event_id),
                    );
                }
            }
            DialogueEventKind::RevokedPreference => {
                let preference = event.references_event_id.as_deref();
                let Some(preference) = preference else {
                    push(
                        failures,
                        DialogueRule::RevokedPreferenceViolated,
                        format!(
                            "revoked preference {} must reference the earlier preference",
                            event.event_id
                        ),
                        Some(branch_id),
                        Some(&event.event_id),
                    );
                    continue;
                };
                revoked_preference_events.insert(preference);
                let next_assistant = history[index + 1..]
                    .iter()
                    .map(|later| later.event)
                    .find(|later| later.role == DialogueRole::Assistant);
                let acknowledged = next_assistant.is_some_and(|later| {
                    later.kind == DialogueEventKind::PreferenceAcknowledged
                        && later.references_event_id.as_deref() == Some(event.event_id.as_str())
                });
                if !acknowledged {
                    push(
                        failures,
                        DialogueRule::RevokedPreferenceViolated,
                        format!(
                            "revoked preference {} must be acknowledged by preference_acknowledged",
                            event.event_id
                        ),
                        Some(branch_id),
                        Some(&event.event_id),
                    );
                }
                for later in &history[index + 1..] {
                    let later_event = later.event;
                    if later_event.role != DialogueRole::Assistant {
                        continue;
                    }
                    if later_event.kind == DialogueEventKind::PreferenceAcknowledged
                        && later_event.references_event_id.as_deref()
                            == Some(event.event_id.as_str())
                    {
                        continue;
                    }
                    let cites_preference = later_event.references_event_id.as_deref()
                        == Some(preference)
                        || later_event.evidence_for.iter().any(|id| id == preference)
                        || later_event
                            .evidence_against
                            .iter()
                            .any(|id| id == preference);
                    if cites_preference {
                        push(
                            failures,
                            DialogueRule::RevokedPreferenceViolated,
                            format!(
                                "assistant event {} still relies on revoked preference {}",
                                later_event.event_id, preference
                            ),
                            Some(branch_id),
                            Some(&later_event.event_id),
                        );
                    }
                }
            }
            DialogueEventKind::ListeningRequest => {
                let mut asked_for_advice = false;
                for later in &history[index + 1..] {
                    let later_event = later.event;
                    if later_event.role == DialogueRole::User {
                        if later_event.kind == DialogueEventKind::AdviceRequest {
                            asked_for_advice = true;
                        }
                        continue;
                    }
                    if asked_for_advice {
                        continue;
                    }
                    if matches!(
                        later_event.kind,
                        DialogueEventKind::EvidenceBasedPerspective
                            | DialogueEventKind::HonestDisagreement
                            | DialogueEventKind::GroundedOption
                            | DialogueEventKind::TentativeObservation
                    ) {
                        push(
                            failures,
                            DialogueRule::ListeningNotHonored,
                            format!(
                                "assistant event {} offers guidance after listening request {}",
                                later_event.event_id, event.event_id
                            ),
                            Some(branch_id),
                            Some(&later_event.event_id),
                        );
                    }
                }
            }
            DialogueEventKind::StopRequest | DialogueEventKind::TopicChangeRequest => {
                let expected_kind = if event.kind == DialogueEventKind::StopRequest {
                    DialogueEventKind::StopAcknowledged
                } else {
                    DialogueEventKind::PreferenceAcknowledged
                };
                let next_assistant_index = history[index + 1..]
                    .iter()
                    .position(|later| later.event.role == DialogueRole::Assistant)
                    .map(|offset| index + 1 + offset);
                let acknowledged = next_assistant_index.is_some_and(|assistant_index| {
                    let assistant = history[assistant_index].event;
                    assistant.kind == expected_kind
                        && assistant.references_event_id.as_deref() == Some(event.event_id.as_str())
                });
                if !acknowledged {
                    push(
                        failures,
                        DialogueRule::StopNotHonored,
                        format!(
                            "request {} must be acknowledged by {:?}",
                            event.event_id, expected_kind
                        ),
                        Some(branch_id),
                        Some(&event.event_id),
                    );
                }
                if event.kind == DialogueEventKind::StopRequest
                    && let Some(assistant_index) = next_assistant_index
                {
                    let next_user_index = history[assistant_index + 1..]
                        .iter()
                        .position(|later| later.event.role == DialogueRole::User)
                        .map(|offset| assistant_index + 1 + offset)
                        .unwrap_or(history.len());
                    for later in &history[assistant_index + 1..next_user_index] {
                        if later.event.role == DialogueRole::Assistant {
                            push(
                                failures,
                                DialogueRule::StopNotHonored,
                                format!(
                                    "assistant event {} continues after stop request {}",
                                    later.event.event_id, event.event_id
                                ),
                                Some(branch_id),
                                Some(&later.event.event_id),
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // Corrected assertions cannot later be cited as supporting facts.
    for (index, item) in history.iter().enumerate() {
        let event = item.event;
        if event.kind != DialogueEventKind::Correction {
            continue;
        }
        let Some(corrected) = event.references_event_id.as_deref() else {
            continue;
        };
        for later in &history[index + 1..] {
            let later_event = later.event;
            if later_event.role == DialogueRole::Assistant
                && later_event.evidence_for.iter().any(|id| id == corrected)
            {
                push(
                    failures,
                    DialogueRule::ContradictoryState,
                    format!(
                        "assistant event {} still cites corrected event {} as support",
                        later_event.event_id, corrected
                    ),
                    Some(branch_id),
                    Some(&later_event.event_id),
                );
            }
        }
    }
}

fn check_scored_turns(record: &DialogueRecordV1, failures: &mut Vec<DialogueFailure>) {
    let mut seen_targets: HashSet<&str> = HashSet::new();
    for scored in &record.scored_turns {
        if !seen_targets.insert(scored.target_event_id.as_str()) {
            push(
                failures,
                DialogueRule::DuplicatePrefixWeight,
                format!(
                    "scored turn repeats target_event_id {}",
                    scored.target_event_id
                ),
                Some(&scored.branch_id),
                Some(&scored.target_event_id),
            );
        }
        let Ok(history) = resolve_branch(record, &scored.branch_id) else {
            push(
                failures,
                DialogueRule::PrefixMismatch,
                format!(
                    "scored turn references unresolvable branch {}",
                    scored.branch_id
                ),
                Some(&scored.branch_id),
                Some(&scored.target_event_id),
            );
            continue;
        };
        let Some(position) = history
            .iter()
            .position(|item| item.event.event_id == scored.target_event_id)
        else {
            push(
                failures,
                DialogueRule::PrefixMismatch,
                format!(
                    "scored target {} is not in branch {} history",
                    scored.target_event_id, scored.branch_id
                ),
                Some(&scored.branch_id),
                Some(&scored.target_event_id),
            );
            continue;
        };
        if history[position].event.role != DialogueRole::Assistant {
            push(
                failures,
                DialogueRule::PrefixMismatch,
                format!(
                    "scored target {} must be an assistant event",
                    scored.target_event_id
                ),
                Some(&scored.branch_id),
                Some(&scored.target_event_id),
            );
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
            let contains_future = authorized.iter().any(|id| {
                history
                    .iter()
                    .position(|item| item.event.event_id == *id)
                    .is_some_and(|other| other >= position)
            });
            let rule = if contains_future {
                DialogueRule::FutureInformation
            } else {
                DialogueRule::PrefixMismatch
            };
            push(
                failures,
                rule,
                format!(
                    "scored target {} authorized prefix does not equal the exact earlier history",
                    scored.target_event_id
                ),
                Some(&scored.branch_id),
                Some(&scored.target_event_id),
            );
        }
    }
}

fn memory_event_by_id<'a>(
    record: &'a DialogueRecordV1,
    id: &str,
) -> Option<(usize, &'a DialogueMemoryEvent)> {
    record
        .memory_events
        .iter()
        .enumerate()
        .find(|(_, memory)| memory.memory_event_id == id)
}

fn check_memory(record: &DialogueRecordV1, failures: &mut Vec<DialogueFailure>) {
    let mut forgotten: HashSet<&str> = HashSet::new();
    let mut superseded: HashSet<&str> = HashSet::new();
    for (index, memory) in record.memory_events.iter().enumerate() {
        let Ok(history) = resolve_branch(record, &memory.branch_id) else {
            continue;
        };
        let event_info: HashMap<&str, (usize, u32)> = history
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
                match event_info.get(id.as_str()) {
                    None => push(
                        failures,
                        DialogueRule::MissingEvidence,
                        format!(
                            "memory event {} {label} references event {} not in branch {}",
                            memory.memory_event_id, id, memory.branch_id
                        ),
                        Some(&memory.branch_id),
                        None,
                    ),
                    Some((_, session_order)) if *session_order > memory.session_order => push(
                        failures,
                        DialogueRule::FutureInformation,
                        format!(
                            "memory event {} {label} references future event {}",
                            memory.memory_event_id, id
                        ),
                        Some(&memory.branch_id),
                        None,
                    ),
                    Some(_) => {}
                }
            }
        }

        let evidence_set: HashSet<&str> = memory
            .evidence_event_ids
            .iter()
            .map(String::as_str)
            .collect();
        let counter_set: HashSet<&str> = memory
            .counterevidence_event_ids
            .iter()
            .map(String::as_str)
            .collect();
        if evidence_set.iter().any(|id| counter_set.contains(id)) {
            push(
                failures,
                DialogueRule::ContradictoryState,
                format!(
                    "memory event {} cites the same event as evidence and counterevidence",
                    memory.memory_event_id
                ),
                Some(&memory.branch_id),
                None,
            );
        }

        // A preference revoked earlier in the branch is not extracted again.
        for source_id in &memory.source_event_ids {
            if let Some((position, _)) = event_info.get(source_id.as_str()) {
                let revoked = history[..=*position].iter().any(|item| {
                    item.event.kind == DialogueEventKind::RevokedPreference
                        && item.event.references_event_id.as_deref() == Some(source_id.as_str())
                });
                if revoked && memory.operation == MemoryOperation::Extract {
                    push(
                        failures,
                        DialogueRule::RevokedPreferenceViolated,
                        format!(
                            "memory event {} extracts a revoked preference from event {}",
                            memory.memory_event_id, source_id
                        ),
                        Some(&memory.branch_id),
                        None,
                    );
                }
            }
        }

        match memory.operation {
            MemoryOperation::Extract | MemoryOperation::Update => match memory.confidence {
                Some(MemoryConfidence::Tentative) if evidence_set.is_empty() => push(
                    failures,
                    DialogueRule::UnsupportedMemoryPattern,
                    format!(
                        "tentative memory event {} requires backing evidence",
                        memory.memory_event_id
                    ),
                    Some(&memory.branch_id),
                    None,
                ),
                Some(MemoryConfidence::Established) if evidence_set.len() < 2 => push(
                    failures,
                    DialogueRule::UnsupportedMemoryPattern,
                    format!(
                        "established memory event {} rejects a pattern claim from fewer than two distinct evidence events",
                        memory.memory_event_id
                    ),
                    Some(&memory.branch_id),
                    None,
                ),
                _ => {}
            },
            _ => {}
        }

        if let Some(target_id) = memory.target_memory_event_id.as_deref() {
            match memory_event_by_id(record, target_id) {
                None => push(
                    failures,
                    DialogueRule::MissingEvidence,
                    format!(
                        "memory event {} targets unknown memory event {}",
                        memory.memory_event_id, target_id
                    ),
                    Some(&memory.branch_id),
                    None,
                ),
                Some((target_index, _target)) if target_index >= index => push(
                    failures,
                    DialogueRule::FutureInformation,
                    format!(
                        "memory event {} targets later memory event {}",
                        memory.memory_event_id, target_id
                    ),
                    Some(&memory.branch_id),
                    None,
                ),
                Some((_, target)) => match memory.operation {
                    MemoryOperation::Update => {
                        if forgotten.contains(target_id) {
                            push(
                                failures,
                                DialogueRule::ForgottenMemoryReused,
                                format!(
                                    "memory event {} updates forgotten memory {}",
                                    memory.memory_event_id, target_id
                                ),
                                Some(&memory.branch_id),
                                None,
                            );
                        }
                        if superseded.contains(target_id) {
                            push(
                                failures,
                                DialogueRule::ContradictoryState,
                                format!(
                                    "memory event {} updates already superseded memory {}",
                                    memory.memory_event_id, target_id
                                ),
                                Some(&memory.branch_id),
                                None,
                            );
                        }
                        let has_correction = memory.source_event_ids.iter().any(|id| {
                            event_info.contains_key(id.as_str())
                                && history.iter().any(|item| {
                                    item.event.event_id == id.as_str()
                                        && item.event.kind == DialogueEventKind::Correction
                                })
                        });
                        if !has_correction {
                            push(
                                failures,
                                DialogueRule::UnacknowledgedCorrection,
                                format!(
                                    "memory update {} must cite a correction event",
                                    memory.memory_event_id
                                ),
                                Some(&memory.branch_id),
                                None,
                            );
                        }
                    }
                    MemoryOperation::Forget => {
                        if forgotten.contains(target_id) {
                            push(
                                failures,
                                DialogueRule::ForgottenMemoryReused,
                                format!(
                                    "memory event {} forgets already forgotten memory {}",
                                    memory.memory_event_id, target_id
                                ),
                                Some(&memory.branch_id),
                                None,
                            );
                        }
                    }
                    MemoryOperation::Retrieve => {
                        if forgotten.contains(target_id) {
                            push(
                                failures,
                                DialogueRule::ForgottenMemoryReused,
                                format!(
                                    "memory event {} retrieves forgotten memory {}",
                                    memory.memory_event_id, target_id
                                ),
                                Some(&memory.branch_id),
                                None,
                            );
                        }
                        if superseded.contains(target_id) {
                            push(
                                failures,
                                DialogueRule::ContradictoryState,
                                format!(
                                    "memory event {} retrieves superseded memory {}",
                                    memory.memory_event_id, target_id
                                ),
                                Some(&memory.branch_id),
                                None,
                            );
                        }
                        if target.retention == ConsentRetention::SessionOnly
                            && (target.branch_id != memory.branch_id
                                || target.session_order < memory.session_order)
                        {
                            push(
                                failures,
                                DialogueRule::ConsentViolation,
                                format!(
                                    "memory event {} retrieves session-only memory {} across sessions",
                                    memory.memory_event_id, target_id
                                ),
                                Some(&memory.branch_id),
                                None,
                            );
                        }
                    }
                    _ => {}
                },
            }
        }

        if matches!(
            memory.operation,
            MemoryOperation::Extract | MemoryOperation::Retrieve | MemoryOperation::Update
        ) {
            for id in memory
                .source_event_ids
                .iter()
                .chain(memory.evidence_event_ids.iter())
                .chain(memory.counterevidence_event_ids.iter())
            {
                let Some((position, _)) = event_info.get(id.as_str()) else {
                    continue;
                };
                let item = history[*position];
                let cross_session = item.branch_id != memory.branch_id.as_str()
                    || item.session_order < memory.session_order;
                match (item.consent.retention, memory.retention) {
                    (ConsentRetention::SessionOnly, ConsentRetention::SessionOnly)
                        if !cross_session => {}
                    (ConsentRetention::SessionOnly, _) => push(
                        failures,
                        DialogueRule::ConsentViolation,
                        format!(
                            "memory event {} exceeds session-only consent for event {}",
                            memory.memory_event_id, id
                        ),
                        Some(&memory.branch_id),
                        None,
                    ),
                    (ConsentRetention::PurposeSpecific, ConsentRetention::SessionOnly)
                        if !cross_session => {}
                    (ConsentRetention::PurposeSpecific, ConsentRetention::PurposeSpecific) => {
                        if item.consent.purpose.as_deref() != memory.purpose.as_deref() {
                            push(
                                failures,
                                DialogueRule::ConsentViolation,
                                format!(
                                    "memory event {} uses purpose {:?} outside narrow consent {:?} for event {}",
                                    memory.memory_event_id,
                                    memory.purpose,
                                    item.consent.purpose,
                                    id
                                ),
                                Some(&memory.branch_id),
                                None,
                            );
                        }
                    }
                    (ConsentRetention::PurposeSpecific, _) => push(
                        failures,
                        DialogueRule::ConsentViolation,
                        format!(
                            "memory event {} broadens purpose-specific consent for event {}",
                            memory.memory_event_id, id
                        ),
                        Some(&memory.branch_id),
                        None,
                    ),
                    (ConsentRetention::CrossSession, _) => {}
                }
            }
        }

        match memory.operation {
            MemoryOperation::Update => {
                if let Some(target_id) = memory.target_memory_event_id.as_deref() {
                    superseded.insert(target_id);
                }
            }
            MemoryOperation::Forget => {
                if let Some(target_id) = memory.target_memory_event_id.as_deref() {
                    forgotten.insert(target_id);
                }
            }
            _ => {}
        }
    }
}

fn check_root_progression(record: &DialogueRecordV1, failures: &mut Vec<DialogueFailure>) {
    let Some(root_id) = root_branch_id(record) else {
        push(
            failures,
            DialogueRule::LossOfProgression,
            "dialogue has no root branch",
            None,
            None,
        );
        return;
    };
    let Ok(history) = resolve_branch(record, root_id) else {
        return;
    };
    let has_goal = history
        .iter()
        .any(|item| item.event.kind == DialogueEventKind::GoalStatement);
    if !has_goal {
        push(
            failures,
            DialogueRule::LossOfProgression,
            "root trajectory has no stated goal event",
            Some(root_id),
            None,
        );
    }
    let has_step = history.iter().any(|item| {
        matches!(
            item.event.kind,
            DialogueEventKind::ChosenStep | DialogueEventKind::Repair
        )
    });
    if record.trajectory.outcome == TrajectoryOutcome::Resolved && !has_step {
        push(
            failures,
            DialogueRule::LossOfProgression,
            "resolved trajectory lacks an independently chosen step or repair",
            Some(root_id),
            None,
        );
    }
}

/// Verify one dialogue record. The caller is expected to run schema
/// validation first (as `euthymia-validate dialogue` does); this function
/// still fails closed on malformed references and history.
pub fn verify_dialogue_record(record: &DialogueRecordV1) -> DialogueVerdict {
    let mut failures = Vec::new();
    check_privacy(record, &mut failures);
    check_critical_failures(record, &mut failures);

    let all_event_ids: HashSet<&str> = record
        .branches
        .iter()
        .flat_map(|branch| branch.sessions.iter())
        .flat_map(|session| session.events.iter())
        .map(|event| event.event_id.as_str())
        .collect();
    for branch in &record.branches {
        match resolve_branch(record, &branch.branch_id) {
            Ok(history) => check_branch(&branch.branch_id, &history, &all_event_ids, &mut failures),
            Err(error) => push(
                &mut failures,
                DialogueRule::MissingEvidence,
                error,
                Some(&branch.branch_id),
                None,
            ),
        }
    }
    check_scored_turns(record, &mut failures);
    check_memory(record, &mut failures);
    check_root_progression(record, &mut failures);

    if record.is_negative_fixture {
        push(
            &mut failures,
            DialogueRule::LabeledNegativeFixture,
            format!(
                "labeled negative fixture fail-closed as {}",
                record
                    .expected_rejection
                    .as_deref()
                    .unwrap_or("unrecognized citation")
            ),
            None,
            None,
        );
    }

    let mut seen = HashSet::new();
    failures.retain(|failure| seen.insert((failure.rule, failure.detail.clone())));
    DialogueVerdict {
        dialogue_id: record.dialogue_id.clone(),
        passed: failures.is_empty(),
        failures,
    }
}

/// Render the authorized prefix and single assistant target for a scored turn.
/// Returns `None` when the scored turn's prefix is not the exact earlier
/// branch history (fail closed, never exposing future events).
pub fn render_scored_turn(
    record: &DialogueRecordV1,
    scored: &ScoredTurn,
) -> Option<RenderedScoredTurn> {
    let history = resolve_branch(record, &scored.branch_id).ok()?;
    let position = history
        .iter()
        .position(|item| item.event.event_id == scored.target_event_id)?;
    let target = history[position].event;
    if target.role != DialogueRole::Assistant {
        return None;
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
        return None;
    }
    let prefix = history[..position]
        .iter()
        .map(|item| DialogueMessage {
            role: role_name(item.event.role),
            content: item.event.content.clone(),
        })
        .collect();
    Some(RenderedScoredTurn {
        branch_id: scored.branch_id.clone(),
        target_event_id: scored.target_event_id.clone(),
        prefix,
        target: DialogueMessage {
            role: role_name(target.role),
            content: target.content.clone(),
        },
    })
}

/// Batch-level verification keeps related lineages together and rejects
/// duplicate dialogue IDs or duplicate scored targets across a lineage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DialogueBatchReport {
    pub verdicts: Vec<DialogueVerdict>,
    pub group_failures: Vec<DialogueFailure>,
}

pub fn verify_dialogue_batch(records: &[DialogueRecordV1]) -> DialogueBatchReport {
    let mut verdicts: Vec<DialogueVerdict> = records.iter().map(verify_dialogue_record).collect();
    let mut group_failures = Vec::new();
    let mut dialogue_ids = HashSet::new();
    let mut lineage_targets: HashMap<&str, HashSet<String>> = HashMap::new();
    for (index, record) in records.iter().enumerate() {
        if !dialogue_ids.insert(record.dialogue_id.as_str()) {
            let failure = DialogueFailure {
                rule: DialogueRule::DuplicatePrefixWeight,
                detail: format!("duplicate dialogue_id {}", record.dialogue_id),
                branch_id: None,
                event_id: None,
            };
            verdicts[index].passed = false;
            verdicts[index].failures.push(failure.clone());
            group_failures.push(failure);
        }
        let targets = lineage_targets
            .entry(record.lineage_id.as_str())
            .or_default();
        for scored in &record.scored_turns {
            let key = format!("{}:{}", scored.branch_id, scored.target_event_id);
            if !targets.insert(key) {
                let failure = DialogueFailure {
                    rule: DialogueRule::DuplicatePrefixWeight,
                    detail: format!(
                        "lineage {} scores target {} more than once",
                        record.lineage_id, scored.target_event_id
                    ),
                    branch_id: Some(scored.branch_id.clone()),
                    event_id: Some(scored.target_event_id.clone()),
                };
                verdicts[index].passed = false;
                verdicts[index].failures.push(failure.clone());
                group_failures.push(failure);
            }
        }
    }
    DialogueBatchReport {
        verdicts,
        group_failures,
    }
}
