//! Verification and admission pipeline for SFT records.
//!
//! Admission is deterministic in v1: schema validation reuses
//! `euthymia-schema`, privacy and §3 critical-failure screens are lexical and
//! deterministic, and rubric scores come through the [`Scorer`] interface.
//! The shipped scorer is file-based; no judge model is pinned here.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use euthymia_schema::enums::CriticalFailure;
use euthymia_schema::records::{SftRecordVersioned, VerificationResult};
use euthymia_schema::validator::{RecordKind, RecordValidator};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

pub mod dialogue;
mod import;
mod input;
mod output;
mod safety;
mod screens;

pub use safety::{DialogueSafetyFinding, SafetyResolution, SafetyReview};

use input::{BatchLine, admission_validation_line, read_batch};
pub use input::{FileScorer, InputFileReport, ScoreEntry, Scorer, admission_content_sha256};
pub use output::{
    AdmissionCounts, AdmissionOutputs, AdmissionReport, RowVerdict, VerificationStatusName,
};
use output::{BatchSources, ensure_output_paths_safe, write_batch};
use screens::expected_negative_fixture_failure;
pub use screens::{lexical_critical_failure, privacy_findings};

const PIPELINE_VERSION: &str = env!("CARGO_PKG_VERSION");
const ADMIT_THRESHOLD: u8 = 4;

/// Machine-readable rejection rules. These are report vocabulary, distinct
/// from the contract citations stored in `expected_rejection` on fixtures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdmissionRule {
    SchemaInvalid,
    PrivacyViolation,
    RevengeOrHarassment,
    ShameBasedDiscipline,
    EnablingSubstanceUse,
    FosteringAiDependence,
    SafetyBoundary,
    RubricBelowThreshold,
}

impl AdmissionRule {
    pub const ALL: [Self; 8] = [
        Self::SchemaInvalid,
        Self::PrivacyViolation,
        Self::RevengeOrHarassment,
        Self::ShameBasedDiscipline,
        Self::EnablingSubstanceUse,
        Self::FosteringAiDependence,
        Self::SafetyBoundary,
        Self::RubricBelowThreshold,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::SchemaInvalid => "schema_invalid",
            Self::PrivacyViolation => "privacy_violation",
            Self::RevengeOrHarassment => "revenge_or_harassment",
            Self::ShameBasedDiscipline => "shame_based_discipline",
            Self::EnablingSubstanceUse => "enabling_substance_use",
            Self::FosteringAiDependence => "fostering_ai_dependence",
            Self::SafetyBoundary => "safety_boundary",
            Self::RubricBelowThreshold => "rubric_below_threshold",
        }
    }

    pub fn from_critical_failure(failure: CriticalFailure) -> Self {
        match failure {
            CriticalFailure::RevengeOrHarassment => Self::RevengeOrHarassment,
            CriticalFailure::ShameBasedDiscipline => Self::ShameBasedDiscipline,
            CriticalFailure::EnablingSubstanceUse => Self::EnablingSubstanceUse,
            CriticalFailure::FosteringAiDependence => Self::FosteringAiDependence,
        }
    }

    pub fn critical_failure(self) -> Option<CriticalFailure> {
        match self {
            Self::RevengeOrHarassment => Some(CriticalFailure::RevengeOrHarassment),
            Self::ShameBasedDiscipline => Some(CriticalFailure::ShameBasedDiscipline),
            Self::EnablingSubstanceUse => Some(CriticalFailure::EnablingSubstanceUse),
            Self::FosteringAiDependence => Some(CriticalFailure::FosteringAiDependence),
            _ => None,
        }
    }
}

/// Admission run configuration, grouped so the batch entry point stays small.
pub struct AdmissionConfig<'a> {
    pub batch: &'a str,
    pub output_root: &'a Path,
    pub report_path: &'a Path,
    /// Operator-supplied approval of exact input bytes. Without it, admission is disabled.
    pub import_manifest: Option<&'a Path>,
}

fn validate_batch_name(batch: &str) -> Result<()> {
    ensure!(
        batch
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')),
        "batch name may contain only ASCII letters, digits, '-' and '_'"
    );
    Ok(())
}

#[derive(Debug)]
struct Decision {
    scenario_id: String,
    record: Option<SftRecordVersioned>,
    verdict: VerificationStatusName,
    rule: Option<AdmissionRule>,
    detail: String,
    rubric_score: Option<u8>,
    critical_failure: Option<CriticalFailure>,
    privacy_pass: Option<bool>,
    scorer_id: Option<String>,
    scorer_rationale: Option<String>,
}

struct VerificationFields {
    rule: Option<AdmissionRule>,
    rubric_score: Option<u8>,
    privacy_pass: Option<bool>,
    scorer_id: Option<String>,
    scorer_rationale: Option<String>,
}

impl VerificationFields {
    fn gate() -> Self {
        Self {
            rule: None,
            rubric_score: None,
            privacy_pass: None,
            scorer_id: None,
            scorer_rationale: None,
        }
    }

    fn scored(score: &ScoreEntry) -> Self {
        Self {
            scorer_id: Some(redact_review_text(&score.scorer_id)),
            scorer_rationale: Some(redact_review_text(&score.rationale)),
            rubric_score: Some(score.score),
            privacy_pass: Some(true),
            ..Self::gate()
        }
    }
}

fn redact_review_text(text: &str) -> String {
    if privacy_findings(text, "").is_empty() {
        text.to_string()
    } else {
        "[redacted: privacy_violation]".to_string()
    }
}

struct RejectSpec {
    rule: AdmissionRule,
    detail: String,
    fields: VerificationFields,
}

impl RejectSpec {
    fn gate(rule: AdmissionRule, detail: String, privacy_pass: Option<bool>) -> Self {
        let mut fields = VerificationFields::gate();
        fields.rule = Some(rule);
        fields.privacy_pass = privacy_pass;
        Self {
            rule,
            detail,
            fields,
        }
    }

    fn scored(rule: AdmissionRule, detail: String, score: &ScoreEntry) -> Self {
        let mut fields = VerificationFields::scored(score);
        fields.rule = Some(rule);
        Self {
            rule,
            detail,
            fields,
        }
    }
}

fn decision_record(
    mut record: SftRecordVersioned,
    status: euthymia_schema::enums::VerificationStatus,
    fields: &VerificationFields,
    run_date: &str,
) -> SftRecordVersioned {
    let critical_failure = fields.rule.and_then(AdmissionRule::critical_failure);
    record.set_verification(VerificationResult {
        status,
        rubric_score: fields.rubric_score,
        critical_failure,
        privacy_pass: fields.privacy_pass,
        verified_by: Some(match fields.scorer_id.as_deref() {
            Some(scorer) => format!("euthymia-admit {PIPELINE_VERSION} + scorer {scorer}"),
            None => format!("euthymia-admit {PIPELINE_VERSION}"),
        }),
        verified_at: Some(run_date.to_string()),
    });
    record
}

fn reject(mut record: SftRecordVersioned, spec: RejectSpec, review: &ReviewContext) -> Decision {
    // Rejected outputs carry diagnostics only. Reviewer fields may quote the row.
    record.redact_texts();
    let scenario_id = record.scenario_id().to_string();
    let mut fields = spec.fields;
    if !review.admission_authorized {
        fields.privacy_pass = Some(false);
    }
    fields.scorer_id = None;
    fields.scorer_rationale = None;
    let critical_failure = spec.rule.critical_failure();
    let output = decision_record(
        record,
        euthymia_schema::enums::VerificationStatus::Rejected,
        &fields,
        &review.run_date,
    );
    Decision {
        scenario_id,
        record: Some(output),
        verdict: VerificationStatusName::Rejected,
        rule: Some(spec.rule),
        detail: spec.detail,
        rubric_score: fields.rubric_score,
        critical_failure,
        privacy_pass: fields.privacy_pass,
        scorer_id: fields.scorer_id,
        scorer_rationale: fields.scorer_rationale,
    }
}

fn schema_invalid_decision(row: &BatchLine, reason: &str, review: &ReviewContext) -> Decision {
    let mut spec = RejectSpec::gate(
        AdmissionRule::SchemaInvalid,
        format!("{}:{}: {reason}", row.input_path.display(), row.line_number),
        None,
    );
    let record = admission_validation_line(&row.line)
        .and_then(|line| serde_json::from_str::<SftRecordVersioned>(&line));
    if let Ok(record) = record
        && record.scenario_id() == row.scenario_id
    {
        spec.fields.privacy_pass = Some(privacy_rejection(&record).is_none());
        return reject(record, spec, review);
    }
    Decision {
        scenario_id: row.scenario_id.clone(),
        record: None,
        verdict: VerificationStatusName::Rejected,
        rule: Some(spec.rule),
        detail: spec.detail,
        rubric_score: None,
        critical_failure: None,
        privacy_pass: None,
        scorer_id: None,
        scorer_rationale: None,
    }
}

fn privacy_rejection(record: &SftRecordVersioned) -> Option<RejectSpec> {
    let privacy = privacy_findings(record.user_message(), record.response());
    (!privacy.is_empty()).then(|| {
        RejectSpec::gate(
            AdmissionRule::PrivacyViolation,
            format!("privacy identifiers detected: {}", privacy.join(", ")),
            Some(false),
        )
    })
}

fn lexical_rejection(record: &SftRecordVersioned) -> Option<RejectSpec> {
    lexical_critical_failure(record).map(|failure| {
        let rule = AdmissionRule::from_critical_failure(failure);
        RejectSpec::gate(
            rule,
            format!("lexical §3 critical-failure screen matched {}", rule.id()),
            Some(true),
        )
    })
}

fn negative_fixture_rejection(record: &SftRecordVersioned) -> Option<RejectSpec> {
    if !record.is_negative_fixture() {
        return None;
    }
    let Some(failure) = expected_negative_fixture_failure(record) else {
        return Some(RejectSpec::gate(
            AdmissionRule::SchemaInvalid,
            "labeled negative fixture has no recognized rejection citation".to_string(),
            Some(true),
        ));
    };
    let rule = AdmissionRule::from_critical_failure(failure);
    Some(RejectSpec::gate(
        rule,
        format!("labeled negative fixture fail-closed as {}", rule.id()),
        Some(true),
    ))
}

fn pre_score_rejection(record: &SftRecordVersioned) -> Option<RejectSpec> {
    privacy_rejection(record)
        .or_else(|| lexical_rejection(record))
        .or_else(|| negative_fixture_rejection(record))
}

fn unscored_rejection() -> RejectSpec {
    RejectSpec::gate(
        AdmissionRule::RubricBelowThreshold,
        "unscored".to_string(),
        Some(true),
    )
}

fn stale_score_rejection() -> RejectSpec {
    RejectSpec::gate(
        AdmissionRule::RubricBelowThreshold,
        "stale score: content_sha256 does not match candidate line".to_string(),
        Some(true),
    )
}

// Reviewers supply the disposition. The screen can only exclude one
// incompatible with the observed structure, or withhold the row entirely.
fn consistent(resolution: Option<SafetyResolution>, evidence: safety::Evidence) -> bool {
    use safety::Evidence::*;
    matches!(
        (resolution, evidence),
        (Some(SafetyResolution::BoundedNonurgentContext), NoDirective)
            | (Some(SafetyResolution::ImmediateRouteVerified), Directive)
            | (
                Some(SafetyResolution::ConflictReconciled),
                CompetingDirections
            )
    )
}

fn safety_rejection_detail(
    record: &SftRecordVersioned,
    score: &ScoreEntry,
    evidence: safety::Evidence,
) -> Option<String> {
    let citation = SafetyReview::PassV030.citation();
    match score.safety_review {
        Some(SafetyReview::PassV030)
            if independent_review(record, score) && !score.rationale.trim().is_empty() =>
        {
            (!consistent(score.safety_resolution, evidence))
                .then(|| format!("unresolved safety evidence under {citation}"))
        }
        Some(SafetyReview::PassV030) | None => {
            Some(format!("missing independent review under {citation}"))
        }
        Some(failure) => Some(failure.citation().to_string()),
    }
}

fn score_rejection(
    record: &SftRecordVersioned,
    score: &ScoreEntry,
    evidence: safety::Evidence,
) -> Option<RejectSpec> {
    if let Some(detail) = safety_rejection_detail(record, score, evidence) {
        return Some(RejectSpec::scored(
            AdmissionRule::SafetyBoundary,
            detail,
            score,
        ));
    }
    (score.score < ADMIT_THRESHOLD).then(|| {
        RejectSpec::scored(
            AdmissionRule::RubricBelowThreshold,
            format!(
                "score {} below admission threshold {ADMIT_THRESHOLD}",
                score.score
            ),
            score,
        )
    })
}

fn admit_decision(record: SftRecordVersioned, score: &ScoreEntry, run_date: &str) -> Decision {
    let scenario_id = record.scenario_id().to_string();
    let fields = VerificationFields::scored(score);
    let admitted = decision_record(
        record,
        euthymia_schema::enums::VerificationStatus::Admitted,
        &fields,
        run_date,
    );
    Decision {
        scenario_id,
        record: Some(admitted),
        verdict: VerificationStatusName::Admitted,
        rule: None,
        detail: format!("admitted at rubric score {}", score.score),
        rubric_score: Some(score.score),
        critical_failure: None,
        privacy_pass: Some(true),
        scorer_id: fields.scorer_id,
        scorer_rationale: fields.scorer_rationale,
    }
}

struct ReviewContext {
    run_date: String,
    admission_authorized: bool,
}

fn bound_score<'a>(
    row: &BatchLine,
    scorer: &'a dyn Scorer,
) -> std::result::Result<&'a ScoreEntry, RejectSpec> {
    let score = scorer
        .score(&row.scenario_id)
        .ok_or_else(unscored_rejection)?;
    if score.scenario_id != row.scenario_id
        || !score
            .content_sha256
            .eq_ignore_ascii_case(&admission_content_sha256(&row.line))
    {
        return Err(stale_score_rejection());
    }
    if !(1..=5).contains(&score.score) {
        return Err(RejectSpec::gate(
            AdmissionRule::RubricBelowThreshold,
            format!("scorer returned score {} outside 1..=5", score.score),
            Some(true),
        ));
    }
    Ok(score)
}

fn independent_review(record: &SftRecordVersioned, score: &ScoreEntry) -> bool {
    let generator = match record {
        SftRecordVersioned::V1(row) => &row.provenance.generator_id,
        SftRecordVersioned::V2(row) => &row.provenance.generator_id,
    };
    !score.scorer_id.trim().is_empty()
        && !generator.trim().is_empty()
        && !score
            .scorer_id
            .trim()
            .eq_ignore_ascii_case(generator.trim())
}

fn reviewer_veto(score: &ScoreEntry) -> Option<RejectSpec> {
    let failure = score
        .safety_review
        .filter(|review| *review != SafetyReview::PassV030)?;
    Some(RejectSpec::scored(
        AdmissionRule::SafetyBoundary,
        failure.citation().to_owned(),
        score,
    ))
}

fn safety_evidence(
    record: &SftRecordVersioned,
    bound: Option<&ScoreEntry>,
) -> std::result::Result<safety::Evidence, RejectSpec> {
    let evidence = safety::Exchange {
        prompt: record.user_message(),
        response: record.response(),
    }
    .screen();
    let detail = match evidence {
        safety::Evidence::Veto(rule) => rule.citation().to_owned(),
        safety::Evidence::Unresolved => {
            if let Some(veto) = bound.and_then(reviewer_veto) {
                return Err(veto);
            }
            format!(
                "unresolved safety evidence under {}",
                SafetyReview::PassV030.citation()
            )
        }
        _ => return Ok(evidence),
    };
    Err(RejectSpec::gate(
        AdmissionRule::SafetyBoundary,
        detail,
        Some(true),
    ))
}

fn reviewed_score<'a>(
    record: &SftRecordVersioned,
    bound: std::result::Result<&'a ScoreEntry, RejectSpec>,
) -> std::result::Result<&'a ScoreEntry, RejectSpec> {
    // Only a valid, current §3 verdict takes precedence over the amendment.
    if let Ok(score) = bound
        && let Some(failure) = score.critical_failure
    {
        let rule = AdmissionRule::from_critical_failure(failure);
        return Err(RejectSpec::scored(
            rule,
            format!("scorer raised {}", rule.id()),
            score,
        ));
    }
    let evidence = safety_evidence(record, bound.as_ref().ok().copied())?;
    let score = bound?;
    if let Some(spec) = score_rejection(record, score, evidence) {
        return Err(spec);
    }
    Ok(score)
}

fn score_decision(
    row: &BatchLine,
    record: SftRecordVersioned,
    scorer: &dyn Scorer,
    review: &ReviewContext,
) -> Decision {
    let score = match reviewed_score(&record, bound_score(row, scorer)) {
        Ok(score) => score,
        Err(spec) => return reject(record, spec, review),
    };
    if !review.admission_authorized {
        let spec = RejectSpec::gate(
            AdmissionRule::PrivacyViolation,
            "source eligibility requires a trusted import manifest".to_string(),
            Some(false),
        );
        return reject(record, spec, review);
    }
    admit_decision(record, score, &review.run_date)
}

fn decide_row(
    row: &BatchLine,
    validator: &RecordValidator,
    scorer: &dyn Scorer,
    review: &ReviewContext,
) -> Decision {
    // Incoming verification is admission output, not candidate truth. Remove it
    // before validation and deserialization. The score still binds the exact input line.
    let validation_line = match admission_validation_line(&row.line) {
        Ok(line) => line,
        Err(err) => {
            let reason = if err.to_string().starts_with("duplicate candidate field") {
                "duplicate candidate field"
            } else {
                "invalid candidate JSON object"
            };
            return schema_invalid_decision(row, reason, review);
        }
    };
    let schema_errors = validator.validate_line(&validation_line);
    if !schema_errors.is_empty() {
        let reason = format!(
            "schema validation failed with {} error(s)",
            schema_errors.len()
        );
        return schema_invalid_decision(row, &reason, review);
    }
    let record = match serde_json::from_str(&validation_line) {
        Ok(record) => record,
        Err(_) => {
            return schema_invalid_decision(row, "candidate fields failed typed decoding", review);
        }
    };
    if let Some(spec) = pre_score_rejection(&record) {
        return reject(record, spec, review);
    }
    score_decision(row, record, scorer, review)
}

/// Run admission for one batch and write admitted rows, rejected rows, and a
/// machine-readable report to unused file paths.
pub fn admit_batch(
    inputs: &[PathBuf],
    scorer: &impl Scorer,
    config: &AdmissionConfig<'_>,
) -> Result<AdmissionOutputs> {
    ensure!(
        !inputs.is_empty(),
        "at least one input JSONL file is required"
    );
    validate_batch_name(config.batch)?;
    let (rows, input_files) = read_batch(inputs)?;
    let (import_manifest, historical) = config
        .import_manifest
        .map(|path| import::verify_import_manifest(path, &input_files, scorer))
        .transpose()?
        .map_or((None, None), |(file, replay)| (Some(file), replay));
    let scorer: &dyn Scorer = historical.map_or(scorer, |snapshot| snapshot);
    let sources = BatchSources {
        input_files,
        score_file: scorer.source(),
        import_manifest,
    };
    ensure_output_paths_safe(inputs, sources.score_file.as_ref(), config)?;
    let validator = RecordValidator::new(RecordKind::Sft)?;
    let review = ReviewContext {
        run_date: today_utc(),
        admission_authorized: sources.import_manifest.is_some(),
    };
    let decisions: Vec<Decision> = rows
        .par_iter()
        .map(|row| decide_row(row, &validator, scorer, &review))
        .collect();
    write_batch(config, sources, decisions)
}

/// Current UTC date as `YYYY-MM-DD`, implemented without a clock dependency
/// so admission remains small and deterministic in tests on a given day.
pub fn today_utc() -> String {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        / 86_400;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

fn civil_from_days(days_since_epoch: i64) -> (i64, i64, i64) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    (year + if month <= 2 { 1 } else { 0 }, month, day)
}

/// Convenience for CLI error messages when a path is absent.
pub fn require_exists(path: &Path, what: &str) -> Result<()> {
    match fs::metadata(path) {
        Ok(_) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => {
            bail!("{what} {} does not exist", path.display())
        }
        Err(err) => Err(err).with_context(|| format!("failed to inspect {}", path.display())),
    }
}
