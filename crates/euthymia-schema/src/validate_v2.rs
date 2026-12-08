//! Schema-v2 teacher/provenance cross-field validation.

use crate::enums::{GenerationSurface, GeneratorKind, TeacherChannel};
use crate::records::{ProviderEvidenceV2, SftRecordV2, TeacherProvenanceV2};
use crate::validate::{
    calendar_date_error, canonical_record_content_sha256, critical_failure_errors,
    expected_rejection_error_fields, family_code_error, secondary_competency_error_fields,
    valid_calendar_date, verification_date_error,
};

fn lowercase_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn nonempty(value: &str) -> bool {
    !value.trim().is_empty() && value == value.trim()
}

fn two_digits(bytes: &[u8], start: usize) -> Option<u32> {
    std::str::from_utf8(bytes.get(start..start + 2)?)
        .ok()?
        .parse()
        .ok()
}

fn valid_clock_shape(bytes: &[u8]) -> bool {
    bytes.len() >= 8
        && bytes[2] == b':'
        && bytes[5] == b':'
        && [0, 1, 3, 4, 6, 7]
            .into_iter()
            .all(|index| bytes[index].is_ascii_digit())
}

fn valid_clock_values(bytes: &[u8]) -> bool {
    two_digits(bytes, 0).is_some_and(|hour| hour < 24)
        && two_digits(bytes, 3).is_some_and(|minute| minute < 60)
        && two_digits(bytes, 6).is_some_and(|second| second < 60)
}

fn valid_fraction(bytes: &[u8]) -> bool {
    bytes.len() > 9 && bytes[8] == b'.' && bytes[9..].iter().all(u8::is_ascii_digit)
}

fn valid_time_core(core: &str) -> bool {
    let bytes = core.as_bytes();
    if !valid_clock_shape(bytes) || !valid_clock_values(bytes) {
        return false;
    }
    bytes.len() == 8 || valid_fraction(bytes)
}

fn valid_offset_shape(bytes: &[u8]) -> bool {
    bytes.len() == 6
        && matches!(bytes[0], b'+' | b'-')
        && bytes[3] == b':'
        && [1, 2, 4, 5]
            .into_iter()
            .all(|index| bytes[index].is_ascii_digit())
}

fn valid_offset_values(bytes: &[u8]) -> bool {
    two_digits(bytes, 1).is_some_and(|hour| hour <= 23)
        && two_digits(bytes, 4).is_some_and(|minute| minute < 60)
}

fn valid_timezone_offset(offset: &str) -> bool {
    let bytes = offset.as_bytes();
    valid_offset_shape(bytes) && valid_offset_values(bytes)
}

fn valid_timezone_timestamp(value: &str) -> bool {
    if !value.is_ascii() {
        return false;
    }
    let Some((date, time)) = value.split_once('T') else {
        return false;
    };
    if !valid_calendar_date(date) {
        return false;
    }
    if let Some(core) = time.strip_suffix('Z') {
        return valid_time_core(core);
    }
    if time.len() > 6 {
        let split = time.len() - 6;
        return valid_time_core(&time[..split]) && valid_timezone_offset(&time[split..]);
    }
    false
}

struct TextField<'a> {
    name: &'a str,
    value: &'a str,
}

impl<'a> TextField<'a> {
    fn new(name: &'a str, value: &'a str) -> Self {
        Self { name, value }
    }
}

fn hash_error(field: TextField<'_>) -> Option<String> {
    (!lowercase_sha256(field.value))
        .then(|| format!("{} must be lowercase SHA-256 hex", field.name))
}

fn nonempty_error(field: TextField<'_>) -> Option<String> {
    (!nonempty(field.value)).then(|| {
        format!(
            "{} must be nonempty without surrounding whitespace",
            field.name
        )
    })
}

fn required_teacher_hashes(teacher: &TeacherProvenanceV2) -> [TextField<'_>; 5] {
    [
        TextField::new("teacher.task_sha256", &teacher.task_sha256),
        TextField::new("teacher.task_pack_sha256", &teacher.task_pack_sha256),
        TextField::new(
            "teacher.records_artifact_sha256",
            &teacher.records_artifact_sha256,
        ),
        TextField::new("teacher.manifest_sha256", &teacher.manifest_sha256),
        TextField::new(
            "teacher.rights_evidence_sha256",
            &teacher.rights_evidence_sha256,
        ),
    ]
}

fn required_teacher_text(teacher: &TeacherProvenanceV2) -> [TextField<'_>; 3] {
    [
        TextField::new("teacher.thread_id", &teacher.thread_id),
        TextField::new("teacher.model_identity", &teacher.model_identity),
        TextField::new(
            "teacher.rights_evidence_source",
            &teacher.rights_evidence_source,
        ),
    ]
}

fn evidence_core_errors(evidence: &ProviderEvidenceV2) -> Vec<String> {
    let mut errors = Vec::new();
    for field in [
        TextField::new("teacher.provider_evidence.provider", &evidence.provider),
        TextField::new("teacher.provider_evidence.source", &evidence.source),
    ] {
        errors.extend(nonempty_error(field));
    }
    if !valid_timezone_timestamp(&evidence.captured_at) {
        errors.push(
            "teacher.provider_evidence.captured_at must be a timezone-aware RFC3339 timestamp"
                .to_string(),
        );
    }
    errors.extend(hash_error(TextField::new(
        "teacher.provider_evidence.evidence_sha256",
        &evidence.evidence_sha256,
    )));
    errors
}

fn evidence_thread_errors(
    teacher: &TeacherProvenanceV2,
    evidence: &ProviderEvidenceV2,
) -> Vec<String> {
    evidence
        .thread_id
        .as_deref()
        .filter(|thread_id| *thread_id != teacher.thread_id)
        .map(|_| "teacher.provider_evidence.thread_id does not match teacher.thread_id".to_string())
        .into_iter()
        .collect()
}

fn evidence_artifact_errors(
    teacher: &TeacherProvenanceV2,
    evidence: &ProviderEvidenceV2,
) -> Vec<String> {
    let mut errors = Vec::new();
    if let Some(artifact) = evidence.records_artifact_sha256.as_deref() {
        errors.extend(hash_error(TextField::new(
            "teacher.provider_evidence.records_artifact_sha256",
            artifact,
        )));
        if artifact != teacher.records_artifact_sha256 {
            errors.push(
                "teacher.provider_evidence.records_artifact_sha256 does not match teacher.records_artifact_sha256"
                    .to_string(),
            );
        }
    }
    errors
}

fn evidence_binding_errors(
    teacher: &TeacherProvenanceV2,
    evidence: &ProviderEvidenceV2,
) -> Vec<String> {
    let mut errors = evidence_thread_errors(teacher, evidence);
    errors.extend(evidence_artifact_errors(teacher, evidence));
    if evidence.thread_id.is_none() && evidence.records_artifact_sha256.is_none() {
        errors.push(
            "teacher.provider_evidence must bind thread_id or records_artifact_sha256".to_string(),
        );
    }
    errors
}

fn revision_evidence_errors(teacher: &TeacherProvenanceV2) -> Vec<String> {
    match (&teacher.model_revision, &teacher.provider_evidence) {
        (Some(revision), Some(evidence)) => {
            let mut errors: Vec<_> =
                nonempty_error(TextField::new("teacher.model_revision", revision))
                    .into_iter()
                    .collect();
            errors.extend(evidence_core_errors(evidence));
            errors.extend(evidence_binding_errors(teacher, evidence));
            errors
        }
        (Some(_), None) => vec![
            "teacher.model_revision requires independent teacher.provider_evidence".to_string(),
        ],
        (None, _) => Vec::new(),
    }
}

fn teacher_provenance_errors(teacher: &TeacherProvenanceV2) -> Vec<String> {
    let mut errors = Vec::new();
    for field in required_teacher_hashes(teacher) {
        errors.extend(hash_error(field));
    }
    for field in required_teacher_text(teacher) {
        errors.extend(nonempty_error(field));
    }
    if let Some(run_id) = teacher.run_id.as_deref() {
        errors.extend(nonempty_error(TextField::new("teacher.run_id", run_id)));
    }
    if !valid_timezone_timestamp(&teacher.generated_at_timestamp) {
        errors.push(
            "teacher.generated_at_timestamp must be a timezone-aware RFC3339 timestamp".to_string(),
        );
    }
    errors.extend(revision_evidence_errors(teacher));
    errors
}

fn expected_rejection_error_v2(record: &SftRecordV2) -> Option<String> {
    expected_rejection_error_fields(
        record.is_negative_fixture,
        record.expected_rejection.as_deref(),
    )
}

fn secondary_competency_errors_v2(record: &SftRecordV2) -> Vec<String> {
    secondary_competency_error_fields(
        record.primary_competency,
        &record.secondary_competencies,
        record.family,
    )
}

fn base_v2_errors(record: &SftRecordV2) -> Vec<String> {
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
    errors
}

fn taxonomy_cell_error(record: &SftRecordV2) -> Option<String> {
    let expected_cell = format!(
        "{}/{}",
        record.family.as_str(),
        record.primary_competency.as_str()
    );
    (record.provenance.taxonomy_cell != expected_cell).then(|| {
        format!(
            "provenance.taxonomy_cell {:?} does not match record taxonomy cell {expected_cell:?}",
            record.provenance.taxonomy_cell
        )
    })
}

fn provenance_identity_errors(record: &SftRecordV2) -> Vec<String> {
    [
        nonempty_error(TextField::new("lineage_id", &record.lineage_id)),
        nonempty_error(TextField::new(
            "provenance.run_id",
            &record.provenance.run_id,
        )),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn provenance_hash_errors(record: &SftRecordV2) -> Vec<String> {
    let mut errors = Vec::new();
    for field in [
        TextField::new(
            "provenance.taxonomy_sha256",
            &record.provenance.taxonomy_sha256,
        ),
        TextField::new(
            "provenance.content_sha256",
            &record.provenance.content_sha256,
        ),
    ] {
        errors.extend(hash_error(field));
    }
    errors
}

fn canonical_content_error(record: &SftRecordV2) -> Option<String> {
    (lowercase_sha256(&record.provenance.content_sha256)
        && canonical_record_content_sha256(record) != record.provenance.content_sha256)
        .then(|| {
            "provenance.content_sha256 does not match the canonical record content".to_string()
        })
}

fn procedural_surface_errors(record: &SftRecordV2) -> Vec<String> {
    let mut errors = Vec::new();
    if record.provenance.generator_kind != GeneratorKind::Procedural {
        errors.push("procedural surface requires generator_kind procedural".to_string());
    }
    if record.provenance.seed.is_none() {
        errors.push("procedural surface requires a seed".to_string());
    }
    if record.provenance.teacher.is_some() {
        errors.push("procedural surface requires teacher to be null".to_string());
    }
    errors
}

fn expected_teacher_channel(surface: GenerationSurface) -> Option<TeacherChannel> {
    match surface {
        GenerationSurface::HyperagentWeb => Some(TeacherChannel::HyperagentWeb),
        GenerationSurface::HyperagentMcpThread => Some(TeacherChannel::HyperagentMcpThread),
        GenerationSurface::OpenRouter => Some(TeacherChannel::OpenRouter),
        GenerationSurface::MergeGateway => Some(TeacherChannel::MergeGateway),
        GenerationSurface::DeepseekApi => Some(TeacherChannel::DeepseekApi),
        GenerationSurface::Procedural => None,
    }
}

fn teacher_surface_errors(record: &SftRecordV2, surface: GenerationSurface) -> Vec<String> {
    let mut errors = Vec::new();
    if record.provenance.generator_kind != GeneratorKind::Teacher {
        errors.push("teacher generation surface requires generator_kind teacher".to_string());
    }
    let Some(expected_channel) = expected_teacher_channel(surface) else {
        return errors;
    };
    let Some(teacher) = record.provenance.teacher.as_ref() else {
        errors.push("teacher generation surface requires teacher provenance".to_string());
        return errors;
    };
    if teacher.channel != expected_channel {
        errors.push(
            "teacher.channel does not exactly match provenance.generation_surface".to_string(),
        );
    }
    errors.extend(teacher_provenance_errors(teacher));
    errors
}

fn generation_surface_errors(record: &SftRecordV2) -> Vec<String> {
    match record.provenance.generation_surface {
        GenerationSurface::Procedural => procedural_surface_errors(record),
        surface => teacher_surface_errors(record, surface),
    }
}

/// Cross-field rules for an [`SftRecordV2`]. Validation checks evidence shape,
/// consistency, hash formats, and canonical content-hash integrity. Generation
/// and ingest recompute content hashes before writing; admission recomputes a
/// v2 hash if privacy rejection redacts row text.
pub fn sft_v2_cross_field_errors(record: &SftRecordV2) -> Vec<String> {
    let mut errors = base_v2_errors(record);
    errors.extend(taxonomy_cell_error(record));
    errors.extend(provenance_identity_errors(record));
    errors.extend(provenance_hash_errors(record));
    errors.extend(canonical_content_error(record));
    errors.extend(generation_surface_errors(record));
    errors.extend(expected_rejection_error_v2(record));
    errors.extend(secondary_competency_errors_v2(record));
    errors
}
