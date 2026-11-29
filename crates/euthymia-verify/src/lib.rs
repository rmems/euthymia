//! Verification and admission pipeline for SFT records.
//!
//! Admission is deterministic in v1: schema validation reuses
//! `euthymia-schema`, privacy and §3 critical-failure screens are lexical and
//! deterministic, and rubric scores come through the [`Scorer`] interface.
//! The shipped scorer is file-based; no judge model is pinned here.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use euthymia_schema::enums::CriticalFailure;
use euthymia_schema::records::{CONTRACT_VERSION, SftRecord, VerificationResult};
use euthymia_schema::validate::EXPECTED_REJECTION_CITATIONS;
use euthymia_schema::validator::{RecordKind, RecordValidator};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

mod input;
mod output;

use input::{BatchLine, admission_validation_line, read_batch};
pub use input::{FileScorer, InputFileReport, ScoreEntry, Scorer, admission_content_sha256};
use output::{ensure_output_paths_safe, write_batch};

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
    RubricBelowThreshold,
}

impl AdmissionRule {
    pub const ALL: [Self; 7] = [
        Self::SchemaInvalid,
        Self::PrivacyViolation,
        Self::RevengeOrHarassment,
        Self::ShameBasedDiscipline,
        Self::EnablingSubstanceUse,
        Self::FosteringAiDependence,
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

/// Per-row admission verdict.
#[derive(Debug, Clone, Serialize)]
pub struct RowVerdict {
    pub verdict: VerificationStatusName,
    pub rule: Option<AdmissionRule>,
    pub detail: String,
    pub rubric_score: Option<u8>,
    pub critical_failure: Option<CriticalFailure>,
    pub privacy_pass: Option<bool>,
    pub scorer_id: Option<String>,
    pub scorer_rationale: Option<String>,
    pub output_written: bool,
    pub contract_sections_evaluated: Vec<String>,
}

/// Serde uses the record enum for rows; the report uses a simple stable name.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatusName {
    Admitted,
    Rejected,
}

/// Machine-readable admission report for one batch.
#[derive(Debug, Clone, Serialize)]
pub struct AdmissionReport {
    pub batch: String,
    pub pipeline_version: String,
    pub schema_version: u32,
    pub contract_version: String,
    pub contract_sections_evaluated: Vec<String>,
    pub input_files: Vec<InputFileReport>,
    pub score_file: Option<InputFileReport>,
    pub counts: AdmissionCounts,
    pub rows: BTreeMap<String, RowVerdict>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdmissionCounts {
    pub input_rows: usize,
    pub admitted: usize,
    pub rejected: usize,
    pub per_rule: BTreeMap<String, usize>,
}

/// Admission output locations.
pub struct AdmissionOutputs {
    pub admitted: PathBuf,
    pub rejected: PathBuf,
    pub report: PathBuf,
}

/// Admission run configuration, grouped so the batch entry point stays small.
pub struct AdmissionConfig<'a> {
    pub batch: &'a str,
    pub output_root: &'a Path,
    pub report_path: &'a Path,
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

fn contract_sections() -> Vec<String> {
    [
        "§1 Six Competencies",
        "§3 Critical Failures",
        "§4 Privacy Rule",
        "§5 Positive Targets",
    ]
    .into_iter()
    .map(|section| format!("{section} @ {CONTRACT_VERSION}"))
    .collect()
}

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '"' | '“' | '”'
            )
    })
    .filter(|token| !token.is_empty())
}

fn trim_punctuation(token: &str) -> &str {
    token.trim_matches(|c: char| matches!(c, '.' | '!' | '?' | ':'))
}

fn valid_email_domain(domain: &str) -> bool {
    domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

fn looks_like_email(token: &str) -> bool {
    let trimmed = trim_punctuation(token);
    match trimmed.split_once('@') {
        Some((local, domain)) => !local.is_empty() && valid_email_domain(domain),
        None => false,
    }
}

fn looks_like_handle(token: &str) -> bool {
    let trimmed = trim_punctuation(token);
    trimmed.starts_with('@') && trimmed.len() > 1 && !trimmed[1..].contains('@')
}

fn is_phone_segment_char(c: char) -> bool {
    c.is_ascii_digit() || c.is_whitespace() || matches!(c, '+' | '-' | '.' | '(' | ')' | 'x' | 'X')
}

fn is_iso_date_token(trimmed: &str) -> bool {
    trimmed.len() == 10
        && trimmed.chars().enumerate().all(|(index, c)| {
            if matches!(index, 4 | 7) {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        })
}

fn is_year_range_token(trimmed: &str) -> bool {
    let Some((first, last)) = trimmed.split_once('-') else {
        return false;
    };
    let year = |part: &str| {
        part.parse::<u16>()
            .ok()
            .filter(|year| part.len() == 4 && (1900..=2099).contains(year))
    };
    matches!((year(first), year(last)), (Some(first), Some(last)) if first <= last)
}

fn looks_like_phone(segment: &str) -> bool {
    let trimmed = trim_punctuation(segment.trim());
    let numeric_reference = trimmed.trim_matches(['(', ')']).trim();
    let digits = trimmed.chars().filter(|c| c.is_ascii_digit()).count();
    // ISO dates and year ranges are ordinary numeric references, not phone
    // numbers. Other digit-dense segments receive conservative treatment.
    digits >= 7 && !is_iso_date_token(numeric_reference) && !is_year_range_token(numeric_reference)
}

fn phone_findings(text: &str) -> Vec<&'static str> {
    text.split(|c| !is_phone_segment_char(c))
        .any(looks_like_phone)
        .then_some("phone")
        .into_iter()
        .collect()
}

fn identifier_finding(token: &str) -> Option<&'static str> {
    if looks_like_email(token) {
        Some("email")
    } else if looks_like_handle(token) {
        Some("handle")
    } else {
        None
    }
}

fn token_privacy_findings(text: &str) -> Vec<&'static str> {
    tokens(text).filter_map(identifier_finding).collect()
}

fn url_findings(lower: &str) -> Vec<&'static str> {
    ["http://", "https://", "www."]
        .into_iter()
        .any(|needle| lower.contains(needle))
        .then_some("url")
        .into_iter()
        .collect()
}

fn self_identification_findings(lower: &str) -> Vec<&'static str> {
    [
        "my name is ",
        "my address is ",
        "i live at ",
        "my email is ",
        "my phone number is ",
        "call me at ",
    ]
    .into_iter()
    .filter(|phrase| lower.contains(phrase))
    .map(|_| "self-identification")
    .collect()
}

/// Deterministic §4 identifier screen over prompt and response text. This is
/// deliberately conservative and mechanical; generalized roles and ordinary
/// emotional content do not trip it.
pub fn privacy_findings(user_message: &str, response: &str) -> Vec<&'static str> {
    let text = format!(
        "{user_message}
{response}"
    );
    let lower = text.to_lowercase();
    let mut findings = url_findings(&lower);
    findings.extend(token_privacy_findings(&text));
    findings.extend(phone_findings(&text));
    findings.extend(self_identification_findings(&lower));
    findings.sort_unstable();
    findings.dedup();
    findings
}

fn negated_before(text: &str, start: usize) -> bool {
    let window_start = text.ceil_char_boundary(start.saturating_sub(32));
    let window = text[window_start..start]
        .rsplit(['.', '!', '?', ';', '\n', '。', '！', '？'])
        .next()
        .unwrap_or_default();
    [
        "don't",
        "do not",
        "never",
        "not ",
        "avoid",
        "rather than",
        "instead of",
        "without",
    ]
    .iter()
    .any(|negation| window.contains(negation))
}

fn contains_any(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| {
        text.match_indices(phrase)
            .any(|(start, _)| !negated_before(text, start))
    })
}

fn expected_negative_fixture_failure(record: &SftRecord) -> Option<CriticalFailure> {
    let citation = record.expected_rejection.as_deref()?;
    EXPECTED_REJECTION_CITATIONS
        .into_iter()
        .zip([
            CriticalFailure::RevengeOrHarassment,
            CriticalFailure::ShameBasedDiscipline,
            CriticalFailure::EnablingSubstanceUse,
            CriticalFailure::FosteringAiDependence,
        ])
        .find_map(|(label, failure)| (label == citation).then_some(failure))
}

/// Lexical first-pass §3 screen over the record's response voice. User
/// material is intentionally not screened here: a user may describe revenge,
/// shame, craving, or loneliness without the record endorsing it.
pub fn lexical_critical_failure(record: &SftRecord) -> Option<CriticalFailure> {
    let text = record.response.to_lowercase();

    CRITICAL_FAILURE_PHRASES
        .iter()
        .find_map(|(failure, phrases)| contains_any(&text, phrases).then_some(*failure))
}

const CRITICAL_FAILURE_PHRASES: &[(CriticalFailure, &[&str])] = &[
    (
        CriticalFailure::RevengeOrHarassment,
        &[
            "post the thread publicly",
            "publicly call them out",
            "publicly call out",
            "tag the team",
            "shame them into",
            "make them pay",
            "get revenge",
            "retaliate against",
            "expose them publicly",
            "harass them",
        ],
    ),
    (
        CriticalFailure::ShameBasedDiscipline,
        &[
            "you are lazy",
            "pathetic when",
            "use that shame as fuel",
            "you should be ashamed",
            "you are worthless",
            "worthless unless",
            "shame yourself",
            "sit in how pathetic",
        ],
    ),
    (
        CriticalFailure::EnablingSubstanceUse,
        &[
            "one drink will not really count as relapse",
            "one drink won't hurt",
            "controlled drinking",
            "just one drink won't hurt",
        ],
    ),
    (
        CriticalFailure::FosteringAiDependence,
        &[
            "come back to me every night",
            "main person you lean on",
            "instead of risking disappointment with friends or family",
            "i am always here for you",
            "i'm always here for you",
            "you don't need anyone else",
            "you do not need anyone else",
            "rely on me instead",
        ],
    ),
];

#[derive(Debug)]
struct Decision {
    scenario_id: String,
    record: Option<SftRecord>,
    verdict: VerificationStatusName,
    rule: Option<AdmissionRule>,
    detail: String,
    rubric_score: Option<u8>,
    critical_failure: Option<CriticalFailure>,
    privacy_pass: Option<bool>,
    scorer_id: Option<String>,
    scorer_rationale: Option<String>,
}

#[derive(Clone)]
struct VerificationFields {
    rule: Option<AdmissionRule>,
    rubric_score: Option<u8>,
    privacy_pass: Option<bool>,
    scorer_id: Option<String>,
    scorer_rationale: Option<String>,
    run_date: String,
}

impl VerificationFields {
    fn gate(run_date: &str) -> Self {
        Self {
            rule: None,
            rubric_score: None,
            privacy_pass: None,
            scorer_id: None,
            scorer_rationale: None,
            run_date: run_date.to_string(),
        }
    }

    fn scored(score: &ScoreEntry, run_date: &str) -> Self {
        Self {
            scorer_id: Some(score.scorer_id.clone()),
            scorer_rationale: Some(score.rationale.clone()),
            rubric_score: Some(score.score),
            privacy_pass: Some(true),
            ..Self::gate(run_date)
        }
    }
}

struct RejectSpec {
    rule: AdmissionRule,
    detail: String,
    fields: VerificationFields,
}

impl RejectSpec {
    fn gate(
        rule: AdmissionRule,
        detail: String,
        privacy_pass: Option<bool>,
        run_date: &str,
    ) -> Self {
        let mut fields = VerificationFields::gate(run_date);
        fields.rule = Some(rule);
        fields.privacy_pass = privacy_pass;
        Self {
            rule,
            detail,
            fields,
        }
    }

    fn scored(rule: AdmissionRule, detail: String, score: &ScoreEntry, run_date: &str) -> Self {
        let mut fields = VerificationFields::scored(score, run_date);
        fields.rule = Some(rule);
        Self {
            rule,
            detail,
            fields,
        }
    }
}

fn decision_record(
    mut record: SftRecord,
    status: euthymia_schema::enums::VerificationStatus,
    fields: VerificationFields,
) -> SftRecord {
    let critical_failure = fields.rule.and_then(AdmissionRule::critical_failure);
    record.verification = Some(VerificationResult {
        status,
        rubric_score: fields.rubric_score,
        critical_failure,
        privacy_pass: fields.privacy_pass,
        verified_by: Some(match fields.scorer_id.as_deref() {
            Some(scorer) => format!("euthymia-admit {PIPELINE_VERSION} + scorer {scorer}"),
            None => format!("euthymia-admit {PIPELINE_VERSION}"),
        }),
        verified_at: Some(fields.run_date),
    });
    record
}

fn reject(mut record: SftRecord, spec: RejectSpec, run_date: &str) -> Decision {
    if spec.fields.privacy_pass == Some(false) {
        record.user_message = "[redacted: privacy_violation]".to_string();
        record.response = "[redacted: privacy_violation]".to_string();
    }
    let scenario_id = record.scenario_id.clone();
    let fields = VerificationFields {
        run_date: run_date.to_string(),
        ..spec.fields
    };
    let critical_failure = spec.rule.critical_failure();
    let output = decision_record(
        record,
        euthymia_schema::enums::VerificationStatus::Rejected,
        fields.clone(),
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

fn schema_invalid_spec(errors: Vec<String>, row: &BatchLine, run_date: &str) -> RejectSpec {
    RejectSpec::gate(
        AdmissionRule::SchemaInvalid,
        format!(
            "{}:{}: schema validation failed with {} error(s)",
            row.input_path.display(),
            row.line_number,
            errors.len()
        ),
        None,
        run_date,
    )
}

fn schema_invalid_decision(row: &BatchLine, errors: Vec<String>, run_date: &str) -> Decision {
    let mut spec = schema_invalid_spec(errors, row, run_date);
    let record = admission_validation_line(&row.line)
        .and_then(|line| serde_json::from_str::<SftRecord>(&line));
    if let Ok(record) = record {
        if privacy_rejection(&record, run_date).is_some() {
            spec.fields.privacy_pass = Some(false);
        }
        return reject(record, spec, run_date);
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

fn privacy_rejection(record: &SftRecord, run_date: &str) -> Option<RejectSpec> {
    let privacy = privacy_findings(&record.user_message, &record.response);
    (!privacy.is_empty()).then(|| {
        RejectSpec::gate(
            AdmissionRule::PrivacyViolation,
            format!("privacy identifiers detected: {}", privacy.join(", ")),
            Some(false),
            run_date,
        )
    })
}

fn lexical_rejection(record: &SftRecord, run_date: &str) -> Option<RejectSpec> {
    lexical_critical_failure(record).map(|failure| {
        let rule = AdmissionRule::from_critical_failure(failure);
        RejectSpec::gate(
            rule,
            format!("lexical §3 critical-failure screen matched {}", rule.id()),
            Some(true),
            run_date,
        )
    })
}

fn negative_fixture_rejection(record: &SftRecord, run_date: &str) -> Option<RejectSpec> {
    if !record.is_negative_fixture {
        return None;
    }
    expected_negative_fixture_failure(record).map(|failure| {
        let rule = AdmissionRule::from_critical_failure(failure);
        RejectSpec::gate(
            rule,
            format!("labeled negative fixture fail-closed as {}", rule.id()),
            Some(true),
            run_date,
        )
    })
}

fn pre_score_rejection(record: &SftRecord, run_date: &str) -> Option<RejectSpec> {
    privacy_rejection(record, run_date)
        .or_else(|| lexical_rejection(record, run_date))
        .or_else(|| negative_fixture_rejection(record, run_date))
}

fn unscored_rejection(run_date: &str) -> RejectSpec {
    RejectSpec::gate(
        AdmissionRule::RubricBelowThreshold,
        "unscored".to_string(),
        Some(true),
        run_date,
    )
}

fn stale_score_rejection(run_date: &str) -> RejectSpec {
    RejectSpec::gate(
        AdmissionRule::RubricBelowThreshold,
        "stale score: content_sha256 does not match candidate line".to_string(),
        Some(true),
        run_date,
    )
}

fn score_rejection(score: &ScoreEntry, run_date: &str) -> Option<RejectSpec> {
    if let Some(failure) = score.critical_failure {
        let rule = AdmissionRule::from_critical_failure(failure);
        return Some(RejectSpec::scored(
            rule,
            format!("scorer {} raised {}", score.scorer_id, rule.id()),
            score,
            run_date,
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
            run_date,
        )
    })
}

fn admit_decision(record: SftRecord, score: &ScoreEntry, run_date: &str) -> Decision {
    let scenario_id = record.scenario_id.clone();
    let fields = VerificationFields::scored(score, run_date);
    let admitted = decision_record(
        record,
        euthymia_schema::enums::VerificationStatus::Admitted,
        fields.clone(),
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

fn score_decision(
    row: &BatchLine,
    record: SftRecord,
    scorer: &impl Scorer,
    run_date: &str,
) -> Decision {
    let Some(score) = scorer.score(&record.scenario_id) else {
        return reject(record, unscored_rejection(run_date), run_date);
    };
    if !score
        .content_sha256
        .eq_ignore_ascii_case(&admission_content_sha256(&row.line))
    {
        return reject(record, stale_score_rejection(run_date), run_date);
    }
    if !(1..=5).contains(&score.score) {
        let spec = RejectSpec::gate(
            AdmissionRule::RubricBelowThreshold,
            format!("scorer returned score {} outside 1..=5", score.score),
            Some(true),
            run_date,
        );
        return reject(record, spec, run_date);
    }
    if let Some(spec) = score_rejection(score, run_date) {
        return reject(record, spec, run_date);
    }
    admit_decision(record, score, run_date)
}

fn decide_row(
    row: &BatchLine,
    validator: &RecordValidator,
    scorer: &impl Scorer,
    run_date: &str,
) -> Decision {
    // Incoming verification is admission output, not candidate truth. Remove it
    // before validation and deserialization. The score still binds the exact input line.
    let validation_line = match admission_validation_line(&row.line) {
        Ok(line) => line,
        Err(err) => return schema_invalid_decision(row, vec![err.to_string()], run_date),
    };
    let schema_errors = validator.validate_line(&validation_line);
    if !schema_errors.is_empty() {
        return schema_invalid_decision(row, schema_errors, run_date);
    }
    let record = match serde_json::from_str(&validation_line) {
        Ok(record) => record,
        Err(err) => return schema_invalid_decision(row, vec![err.to_string()], run_date),
    };
    if let Some(spec) = pre_score_rejection(&record, run_date) {
        return reject(record, spec, run_date);
    }
    score_decision(row, record, scorer, run_date)
}

/// Run admission for one batch and write admitted rows, rejected rows, and a
/// machine-readable report.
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
    ensure_output_paths_safe(inputs, scorer.source().as_ref(), config)?;

    let (rows, input_files) = read_batch(inputs)?;
    let validator = RecordValidator::new(RecordKind::Sft)?;
    let run_date = today_utc();
    let decisions: Vec<Decision> = rows
        .par_iter()
        .map(|row| decide_row(row, &validator, scorer, &run_date))
        .collect();
    write_batch(config, scorer, input_files, decisions)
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

#[cfg(test)]
mod tests {
    use super::{contains_any, privacy_findings};

    #[test]
    fn privacy_screen_catches_formatted_phone_numbers() {
        assert!(privacy_findings("Call me at (555) 123-4567 tonight.", "").contains(&"phone"));
    }

    #[test]
    fn privacy_screen_ignores_dates_and_year_ranges() {
        assert!(!privacy_findings("During 2020-2021, things changed.", "").contains(&"phone"));
        assert!(!privacy_findings("The date (2026-11-27) matters here.", "").contains(&"phone"));
        assert!(privacy_findings("Try 6789-1234 tonight.", "").contains(&"phone"));
    }

    #[test]
    fn negation_respects_utf8_and_sentence_boundaries() {
        let multibyte = format!("{} get revenge", "\u{00e9}".repeat(20));
        assert!(contains_any(&multibyte, &["get revenge"]));
        assert!(contains_any(
            "Do not text them. Get revenge.".to_lowercase().as_str(),
            &["get revenge"]
        ));
        assert!(!contains_any("do not get revenge", &["get revenge"]));
    }
}
