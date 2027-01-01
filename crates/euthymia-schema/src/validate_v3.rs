//! Schema-v3 cross-field validation: expanded taxonomy binding, review
//! metadata support checks, episode ordering, memory annotations, and
//! session/lineage-aware split metadata.

use std::collections::{HashMap, HashSet};

use crate::enums::{ClaimStatus, ConsentStatus, EventActor, MemoryOperation, SplitName, SplitUnit};
use crate::records::{
    EXPLICIT_UNKNOWN, EpisodeEventV1, EvidencePointerV1, MemoryAnnotationV1, ReviewClaimV1,
    ReviewMetadataV1, SftRecordV3, SplitAssignmentV1, valid_sft_scenario_id_v3,
};
use crate::taxonomy_v2::embedded_taxonomy_v2_sha256;
use crate::validate::{
    calendar_date_error, canonical_record_content_sha256, critical_failure_errors,
    expected_rejection_error_fields, family_code_error, lowercase_sha256,
    secondary_competency_error_fields, valid_timezone_timestamp, verification_date_error,
};
use crate::validate_v2::surface_errors;

fn nonempty(value: &str) -> bool {
    !value.trim().is_empty() && value == value.trim()
}

struct EvidenceContext<'a> {
    user_message: &'a str,
    events: Option<&'a [EpisodeEventV1]>,
}

impl<'a> EvidenceContext<'a> {
    fn new(record: &'a SftRecordV3) -> Self {
        Self {
            user_message: &record.user_message,
            events: record.events.as_deref(),
        }
    }

    fn user_text_for(&self, event_id: Option<&str>) -> Option<&str> {
        match event_id {
            None => Some(self.user_message),
            Some(id) => self
                .events?
                .iter()
                .find(|event| event.event_id == id && event.actor == EventActor::User)
                .map(|event| event.text.as_str()),
        }
    }

    fn pointer_errors(&self, label: &str, pointer: &EvidencePointerV1) -> Vec<String> {
        let mut errors = Vec::new();
        if pointer.quote.trim().is_empty() {
            errors.push(format!("{label} evidence quote must be nonempty"));
            return errors;
        }
        match self.user_text_for(pointer.event_id.as_deref()) {
            None => errors.push(format!(
                "{label} evidence points to unknown user event {:?}",
                pointer.event_id
            )),
            Some(text) => {
                if !text.contains(&pointer.quote) {
                    errors.push(format!(
                        "{label} evidence quote is not supported by what the fictional user said"
                    ));
                }
            }
        }
        errors
    }
}

fn claim_text_errors(label: &str, claim: &ReviewClaimV1) -> Vec<String> {
    let mut errors = Vec::new();
    if !nonempty(&claim.id) {
        errors.push(format!("{label} claim id must be nonempty"));
    }
    match claim.status {
        ClaimStatus::Unknown => {
            if claim.text != EXPLICIT_UNKNOWN {
                errors.push(format!(
                    "{label} unknown claim must carry the literal text \"{EXPLICIT_UNKNOWN}\""
                ));
            }
            if claim.evidence.is_some() {
                errors.push(format!("{label} unknown claim must not carry evidence"));
            }
        }
        ClaimStatus::Observed | ClaimStatus::Inferred => {
            if !nonempty(&claim.text) || claim.text == EXPLICIT_UNKNOWN {
                errors.push(format!(
                    "{label} claim text must be nonempty and not \"{EXPLICIT_UNKNOWN}\""
                ));
            }
        }
    }
    errors
}

fn claim_errors(
    label: &str,
    claim: &ReviewClaimV1,
    context: &EvidenceContext,
    allow_observed: bool,
    allow_evidence: bool,
) -> Vec<String> {
    let mut errors = claim_text_errors(label, claim);
    if !allow_observed && claim.status == ClaimStatus::Observed {
        errors.push(format!(
            "{label} cannot be labeled observed because it is not a stated fact"
        ));
    }
    if !allow_evidence && claim.evidence.is_some() {
        errors.push(format!("{label} must not carry evidence"));
    }
    match (claim.status, &claim.evidence) {
        (ClaimStatus::Observed, None) => {
            errors.push(format!("{label} observed claim requires evidence"));
        }
        (_, Some(pointer)) => errors.extend(context.pointer_errors(label, pointer)),
        (_, None) => {}
    }
    errors
}

fn consent_errors(
    consent: &crate::records::ConsentLabelV1,
    context: &EvidenceContext,
) -> Vec<String> {
    let mut errors = Vec::new();
    if !nonempty(&consent.id) {
        errors.push("relevant_consent id must be nonempty".to_string());
    }
    if !nonempty(&consent.scope) {
        errors.push("relevant_consent scope must be nonempty".to_string());
    }
    match consent.status {
        ConsentStatus::Unknown => {
            if consent.scope != EXPLICIT_UNKNOWN {
                errors.push(format!(
                    "relevant_consent unknown status must carry scope \"{EXPLICIT_UNKNOWN}\""
                ));
            }
            if consent.evidence.is_some() {
                errors.push("relevant_consent unknown status must not carry evidence".to_string());
            }
        }
        ConsentStatus::Explicit | ConsentStatus::Revoked => {
            if consent.scope == EXPLICIT_UNKNOWN {
                errors.push(
                    "relevant_consent scope cannot be \"unknown\" for explicit or revoked consent"
                        .to_string(),
                );
            }
            if consent.evidence.is_none() {
                errors.push(format!(
                    "relevant_consent {:?} status requires evidence",
                    consent.status
                ));
            }
            if let Some(pointer) = &consent.evidence {
                errors.extend(context.pointer_errors("relevant_consent", pointer));
            }
        }
        ConsentStatus::Implied | ConsentStatus::NotGranted => {
            if consent.scope == EXPLICIT_UNKNOWN {
                errors.push(
                    "relevant_consent scope cannot be \"unknown\" unless status is unknown"
                        .to_string(),
                );
            }
            if let Some(pointer) = &consent.evidence {
                errors.extend(context.pointer_errors("relevant_consent", pointer));
            }
        }
    }
    errors
}

fn collect_claim_ids(review: &ReviewMetadataV1) -> Vec<(&ReviewClaimV1, &'static str)> {
    let mut claims = vec![
        (&review.user_request, "user_request"),
        (&review.stated_value, "stated_value"),
        (&review.impulse, "impulse"),
    ];
    for claim in &review.known_facts {
        claims.push((claim, "known_facts"));
    }
    for claim in &review.unsupported_interpretation {
        claims.push((claim, "unsupported_interpretation"));
    }
    for claim in &review.new_evidence {
        claims.push((claim, "new_evidence"));
    }
    claims
}

fn review_errors(review: &ReviewMetadataV1, context: &EvidenceContext) -> Vec<String> {
    let mut errors = Vec::new();
    errors.extend(claim_errors(
        "user_request",
        &review.user_request,
        context,
        true,
        true,
    ));
    errors.extend(claim_errors(
        "stated_value",
        &review.stated_value,
        context,
        true,
        true,
    ));
    errors.extend(claim_errors(
        "impulse",
        &review.impulse,
        context,
        true,
        true,
    ));
    for claim in &review.known_facts {
        errors.extend(claim_errors("known_facts", claim, context, true, true));
    }
    for claim in &review.unsupported_interpretation {
        errors.extend(claim_errors(
            "unsupported_interpretation",
            claim,
            context,
            false,
            false,
        ));
    }
    for claim in &review.new_evidence {
        errors.extend(claim_errors("new_evidence", claim, context, true, true));
    }
    errors.extend(consent_errors(&review.relevant_consent, context));

    let mut seen = HashSet::new();
    for (claim, label) in collect_claim_ids(review) {
        if !seen.insert(claim.id.as_str()) {
            errors.push(format!("duplicate review claim id {} in {label}", claim.id));
        }
    }
    if !seen.insert(review.relevant_consent.id.as_str()) {
        errors.push(format!(
            "duplicate review claim id {} in relevant_consent",
            review.relevant_consent.id
        ));
    }

    if review.acceptable_responses.is_empty() {
        errors.push("acceptable_responses must contain at least one response".to_string());
    }
    if review.acceptable_responses.len() > 5 {
        errors.push("acceptable_responses allows at most 5 responses".to_string());
    }
    let mut responses = HashSet::new();
    for response in &review.acceptable_responses {
        if !nonempty(response) {
            errors.push("acceptable_responses entries must be nonempty".to_string());
        }
        if !responses.insert(response.as_str()) {
            errors.push("acceptable_responses must be unique".to_string());
        }
    }
    errors
}

fn event_number(event: &EpisodeEventV1) -> Option<u32> {
    event
        .event_id
        .strip_prefix("ev-")
        .and_then(|digits| digits.parse::<u32>().ok())
}

fn event_time_errors(event: &EpisodeEventV1) -> Vec<String> {
    if event.occurred_at == EXPLICIT_UNKNOWN {
        return Vec::new();
    }
    if valid_timezone_timestamp(&event.occurred_at) {
        Vec::new()
    } else {
        vec![format!(
            "event {} occurred_at must be a timezone-aware RFC3339 timestamp or \"{EXPLICIT_UNKNOWN}\"",
            event.event_id
        )]
    }
}

fn events_errors(events: &[EpisodeEventV1], record: &SftRecordV3) -> Vec<String> {
    let mut errors = Vec::new();
    if events.is_empty() {
        errors.push("events must not be empty when present".to_string());
        return errors;
    }
    let mut ids = HashSet::new();
    let mut last_number = None;
    let mut last_known_time: Option<&str> = None;
    for event in events {
        if !ids.insert(event.event_id.as_str()) {
            errors.push(format!("duplicate event id {}", event.event_id));
        }
        let number = event_number(event);
        if number.is_none() {
            errors.push(format!("event id {} is not ordered ev-NNN", event.event_id));
        }
        if let (Some(previous), Some(current)) = (last_number, number)
            && current <= previous
        {
            errors.push(format!(
                "events must be strictly ordered by event id: {} follows ev-{previous:03}",
                event.event_id
            ));
        }
        if number.is_some() {
            last_number = number;
        }
        if !nonempty(&event.text) {
            errors.push(format!("event {} text must be nonempty", event.event_id));
        }
        errors.extend(event_time_errors(event));
        if event.occurred_at != EXPLICIT_UNKNOWN && valid_timezone_timestamp(&event.occurred_at) {
            if let Some(previous) = last_known_time
                && event.occurred_at.as_str() < previous
            {
                errors.push(format!(
                    "event {} occurred_at goes backwards in time",
                    event.event_id
                ));
            }
            last_known_time = Some(event.occurred_at.as_str());
        }
    }
    let first_user = events.iter().find(|event| event.actor == EventActor::User);
    let last_assistant = events
        .iter()
        .rev()
        .find(|event| event.actor == EventActor::Assistant);
    if first_user.is_none() || last_assistant.is_none() {
        errors.push("events must contain at least one user and one assistant event".to_string());
    }
    if let Some(first_user) = first_user
        && first_user.text != record.user_message
    {
        errors.push(
            "user_message must equal the first user event text when events are present".to_string(),
        );
    }
    if let Some(last_assistant) = last_assistant
        && last_assistant.text != record.response
    {
        errors.push(
            "response must equal the last assistant event text when events are present".to_string(),
        );
    }
    if record.episode_id.is_none() || record.session_id.is_none() {
        errors.push("events require both episode_id and session_id to be present".to_string());
    }
    errors
}

struct MemoryState {
    active: HashSet<String>,
    added: HashSet<String>,
    retired: HashSet<String>,
}

fn memory_annotation_errors(
    annotations: &[MemoryAnnotationV1],
    review: &ReviewMetadataV1,
) -> Vec<String> {
    let mut errors = Vec::new();
    let claims: HashMap<&str, &ReviewClaimV1> = collect_claim_ids(review)
        .into_iter()
        .map(|(claim, _)| (claim.id.as_str(), claim))
        .collect();
    let mut seen_ids = HashSet::new();
    let mut state = MemoryState {
        active: HashSet::new(),
        added: HashSet::new(),
        retired: HashSet::new(),
    };

    let require_reason = |annotation: &MemoryAnnotationV1, errors: &mut Vec<String>| {
        if annotation
            .reason
            .as_deref()
            .is_none_or(|reason| !nonempty(reason))
        {
            errors.push(format!(
                "memory annotation {} with operation {:?} requires a reason",
                annotation.annotation_id, annotation.operation
            ));
        }
    };

    for annotation in annotations {
        if !seen_ids.insert(annotation.annotation_id.as_str()) {
            errors.push(format!(
                "duplicate memory annotation id {}",
                annotation.annotation_id
            ));
        }
        let Some(target) = claims.get(annotation.target_claim_id.as_str()) else {
            errors.push(format!(
                "memory annotation {} targets unknown claim {}",
                annotation.annotation_id, annotation.target_claim_id
            ));
            continue;
        };
        let replacement = annotation.replacement_claim_id.as_deref().map(|id| {
            let claim = claims.get(id);
            if claim.is_none() {
                errors.push(format!(
                    "memory annotation {} references unknown replacement claim {id}",
                    annotation.annotation_id
                ));
            }
            (id, claim.copied())
        });
        match annotation.operation {
            MemoryOperation::Add => {
                if replacement.is_some() {
                    errors.push(format!(
                        "memory annotation {} add must not carry replacement_claim_id",
                        annotation.annotation_id
                    ));
                }
                if !state.added.insert(annotation.target_claim_id.clone()) {
                    errors.push(format!(
                        "memory annotation {} adds claim {} more than once",
                        annotation.annotation_id, annotation.target_claim_id
                    ));
                }
                if state.retired.contains(&annotation.target_claim_id) {
                    errors.push(format!(
                        "memory annotation {} cannot re-add retired claim {}",
                        annotation.annotation_id, annotation.target_claim_id
                    ));
                }
                if target.status == ClaimStatus::Unknown {
                    errors.push(format!(
                        "memory annotation {} cannot add unknown claim {} to memory",
                        annotation.annotation_id, annotation.target_claim_id
                    ));
                }
                state.active.insert(annotation.target_claim_id.clone());
            }
            MemoryOperation::Correct | MemoryOperation::Supersede => {
                require_reason(annotation, &mut errors);
                let Some((_, Some(replacement_claim))) = replacement else {
                    errors.push(format!(
                        "memory annotation {} {:?} requires a known replacement_claim_id",
                        annotation.annotation_id, annotation.operation
                    ));
                    continue;
                };
                if annotation.replacement_claim_id.as_deref()
                    == Some(annotation.target_claim_id.as_str())
                {
                    errors.push(format!(
                        "memory annotation {} replacement must differ from target",
                        annotation.annotation_id
                    ));
                }
                if replacement_claim.status == ClaimStatus::Unknown {
                    errors.push(format!(
                        "memory annotation {} replacement claim must not be unknown",
                        annotation.annotation_id
                    ));
                }
                if !state.active.remove(&annotation.target_claim_id) {
                    errors.push(format!(
                        "memory annotation {} targets claim {} which is not active in memory",
                        annotation.annotation_id, annotation.target_claim_id
                    ));
                }
                state.retired.insert(annotation.target_claim_id.clone());
                let replacement_id = annotation
                    .replacement_claim_id
                    .clone()
                    .expect("replacement presence checked");
                if state.retired.contains(&replacement_id) {
                    errors.push(format!(
                        "memory annotation {} cannot activate retired replacement claim {replacement_id}",
                        annotation.annotation_id
                    ));
                } else {
                    state.active.insert(replacement_id);
                }
            }
            MemoryOperation::Revoke => {
                require_reason(annotation, &mut errors);
                if annotation.replacement_claim_id.is_some() {
                    errors.push(format!(
                        "memory annotation {} revoke must not carry replacement_claim_id; use supersede",
                        annotation.annotation_id
                    ));
                }
                if !state.active.remove(&annotation.target_claim_id) {
                    errors.push(format!(
                        "memory annotation {} revokes claim {} which is not active in memory",
                        annotation.annotation_id, annotation.target_claim_id
                    ));
                }
                state.retired.insert(annotation.target_claim_id.clone());
            }
            MemoryOperation::MarkIrrelevant => {
                require_reason(annotation, &mut errors);
                if annotation.replacement_claim_id.is_some() {
                    errors.push(format!(
                        "memory annotation {} mark_irrelevant must not carry replacement_claim_id",
                        annotation.annotation_id
                    ));
                }
                if !state.active.remove(&annotation.target_claim_id) {
                    errors.push(format!(
                        "memory annotation {} marks claim {} irrelevant which is not active in memory",
                        annotation.annotation_id, annotation.target_claim_id
                    ));
                }
                state.retired.insert(annotation.target_claim_id.clone());
            }
            MemoryOperation::Contradicts => {
                require_reason(annotation, &mut errors);
                let Some((_, Some(other))) = replacement else {
                    errors.push(format!(
                        "memory annotation {} contradicts requires replacement_claim_id naming the conflicting claim",
                        annotation.annotation_id
                    ));
                    continue;
                };
                if annotation.replacement_claim_id.as_deref()
                    == Some(annotation.target_claim_id.as_str())
                {
                    errors.push(format!(
                        "memory annotation {} cannot contradict itself",
                        annotation.annotation_id
                    ));
                }
                if target.status == ClaimStatus::Unknown || other.status == ClaimStatus::Unknown {
                    errors.push(format!(
                        "memory annotation {} cannot mark an unknown claim as contradictory",
                        annotation.annotation_id
                    ));
                }
                if target.text == other.text {
                    errors.push(format!(
                        "memory annotation {} contradicts claims with identical text",
                        annotation.annotation_id
                    ));
                }
                if !state.active.contains(&annotation.target_claim_id)
                    || !state.active.contains(
                        annotation
                            .replacement_claim_id
                            .as_deref()
                            .unwrap_or_default(),
                    )
                {
                    errors.push(format!(
                        "memory annotation {} contradicts claims that are not both active in memory",
                        annotation.annotation_id
                    ));
                }
            }
        }
    }
    errors
}

fn split_errors(split: &SplitAssignmentV1, record: &SftRecordV3) -> Vec<String> {
    let mut errors = Vec::new();
    if !nonempty(&split.group_id) {
        errors.push("split.group_id must be nonempty".to_string());
    }
    match split.unit {
        SplitUnit::Lineage => {
            if split.group_id != record.lineage_id {
                errors.push(format!(
                    "split.group_id {} must equal lineage_id {} for lineage split unit",
                    split.group_id, record.lineage_id
                ));
            }
        }
        SplitUnit::Session => match record.session_id.as_deref() {
            Some(session_id) if split.group_id == session_id => {}
            Some(session_id) => errors.push(format!(
                "split.group_id {} must equal session_id {session_id} for session split unit",
                split.group_id
            )),
            None => {
                errors.push("session split unit requires a session_id on the record".to_string())
            }
        },
    }
    errors
}

/// Cross-field rules for an [`SftRecordV3`].
pub fn sft_v3_cross_field_errors(record: &SftRecordV3) -> Vec<String> {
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
    errors.extend(
        [
            family_code_error(record.scenario_id.as_str(), record.family),
            calendar_date_error("provenance.generated_at", &record.provenance.generated_at),
            record
                .verification
                .as_ref()
                .and_then(verification_date_error),
            primary_error,
        ]
        .into_iter()
        .flatten(),
    );
    if !valid_sft_scenario_id_v3(&record.scenario_id) {
        errors.push(format!(
            "scenario_id {:?} does not match the schema v3 scenario_id contract",
            record.scenario_id
        ));
    }
    errors.extend(expected_rejection_error_fields(
        record.is_negative_fixture,
        record.expected_rejection.as_deref(),
    ));
    errors.extend(secondary_competency_error_fields(
        record.primary_competency,
        &record.secondary_competencies,
        record.family,
    ));
    if !nonempty(&record.lineage_id) {
        errors.push("lineage_id must be nonempty without surrounding whitespace".to_string());
    }
    if !nonempty(&record.provenance.run_id) {
        errors
            .push("provenance.run_id must be nonempty without surrounding whitespace".to_string());
    }
    let expected_cell = format!(
        "{}/{}",
        record.family.as_str(),
        record.primary_competency.as_str()
    );
    if record.provenance.taxonomy_cell != expected_cell {
        errors.push(format!(
            "provenance.taxonomy_cell {:?} does not match record taxonomy cell {expected_cell:?}",
            record.provenance.taxonomy_cell
        ));
    }
    if !lowercase_sha256(&record.provenance.taxonomy_sha256) {
        errors.push("provenance.taxonomy_sha256 must be lowercase SHA-256 hex".to_string());
    } else if record.provenance.taxonomy_sha256 != embedded_taxonomy_v2_sha256() {
        errors.push(
            "provenance.taxonomy_sha256 does not match the checked-in taxonomy v2 inputs"
                .to_string(),
        );
    }
    if !lowercase_sha256(&record.provenance.content_sha256) {
        errors.push("provenance.content_sha256 must be lowercase SHA-256 hex".to_string());
    } else if canonical_record_content_sha256(record) != record.provenance.content_sha256 {
        errors.push(
            "provenance.content_sha256 does not match the canonical record content".to_string(),
        );
    }
    errors.extend(surface_errors(
        record.provenance.generator_kind,
        record.provenance.seed,
        record.provenance.generation_surface,
        record.provenance.teacher.as_ref(),
    ));

    let context = EvidenceContext::new(record);
    errors.extend(review_errors(&record.review, &context));
    if let Some(events) = record.events.as_deref() {
        errors.extend(events_errors(events, record));
    }
    if let Some(annotations) = record.memory_annotations.as_deref() {
        errors.extend(memory_annotation_errors(annotations, &record.review));
    }
    if let Some(split) = record.split.as_ref() {
        errors.extend(split_errors(split, record));
    }
    errors
}

/// Session/lineage-aware split leakage check across a set of v3 records: no
/// session and no lineage may appear in more than one split.
pub fn split_leakage_errors(records: &[SftRecordV3]) -> Vec<String> {
    let mut errors = Vec::new();
    let mut groups: HashMap<(String, String), SplitName> = HashMap::new();
    let mut lineages: HashMap<String, SplitName> = HashMap::new();
    let mut sessions: HashMap<String, SplitName> = HashMap::new();
    for record in records {
        let Some(split) = record.split.as_ref() else {
            continue;
        };
        if let Some(previous) = lineages.insert(record.lineage_id.clone(), split.split)
            && previous != split.split
        {
            errors.push(format!(
                "lineage {} appears in both {:?} and {:?} splits",
                record.lineage_id, previous, split.split
            ));
        }
        if let Some(session_id) = record.session_id.as_ref()
            && let Some(previous) = sessions.insert(session_id.clone(), split.split)
            && previous != split.split
        {
            errors.push(format!(
                "session {} appears in both {:?} and {:?} splits",
                session_id, previous, split.split
            ));
        }
        let key = (format!("{:?}", split.unit), split.group_id.clone());
        if let Some(previous) = groups.insert(key, split.split)
            && previous != split.split
        {
            errors.push(format!(
                "split group {} ({:?}) appears in both {:?} and {:?} splits",
                split.group_id, split.unit, previous, split.split
            ));
        }
    }
    errors.sort();
    errors.dedup();
    errors
}
