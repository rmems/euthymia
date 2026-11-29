//! Verification and admission pipeline for SFT records.
//!
//! Admission is deterministic in v1: schema validation reuses
//! `euthymia-schema`, privacy and §3 critical-failure screens are lexical and
//! deterministic, and rubric scores come through the [`Scorer`] interface.
//! The shipped scorer is file-based; no judge model is pinned here.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use euthymia_schema::enums::CriticalFailure;
use euthymia_schema::records::{
    CONTRACT_VERSION, CURRENT_SCHEMA_VERSION, SftRecord, VerificationResult,
};
use euthymia_schema::validator::{RecordKind, RecordValidator, record_id};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod screens;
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

/// One row in the file-based scorer input.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScoreEntry {
    pub scenario_id: String,
    /// SHA-256 hex of the exact JSONL line this score reviewed, excluding the
    /// trailing newline. This prevents a stale score from approving edited content.
    pub content_sha256: String,
    pub score: u8,
    #[serde(default)]
    pub critical_failure: Option<CriticalFailure>,
    pub scorer_id: String,
    pub rationale: String,
}

/// Deterministic scoring interface. Implementations may be backed by files,
/// reviewing agents, or judge models without changing the admission stages.
pub trait Scorer: Sync {
    fn score(&self, scenario_id: &str) -> Option<&ScoreEntry>;

    /// Where the scores came from, when the implementation is file-backed.
    /// The report carries this hash because score content is admission input.
    fn source(&self) -> Option<InputFileReport> {
        None
    }
}

/// File-based scorer: a JSONL file keyed by `scenario_id`.
pub struct FileScorer {
    entries: HashMap<String, ScoreEntry>,
    source: InputFileReport,
}

impl FileScorer {
    pub fn load(path: &Path) -> Result<Self> {
        let bytes = fs::read(path)
            .with_context(|| format!("failed to read score file {}", path.display()))?;
        let source = InputFileReport {
            path: path.display().to_string(),
            sha256: sha256_bytes(&bytes),
        };
        let text = String::from_utf8(bytes)
            .with_context(|| format!("score file {} is not valid UTF-8", path.display()))?;
        let mut entries = HashMap::new();
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let entry =
                parse_score(line).with_context(|| format!("{}:{}", path.display(), index + 1))?;
            let id = entry.scenario_id.clone();
            ensure!(
                entries.insert(id.clone(), entry).is_none(),
                "{}:{}: duplicate score for {id}",
                path.display(),
                index + 1
            );
        }
        Ok(Self { entries, source })
    }
}

fn parse_score(line: &str) -> Result<ScoreEntry> {
    let entry: ScoreEntry = serde_json::from_str(line).context("invalid score-entry JSON")?;
    ensure!((1..=5).contains(&entry.score), "score must be in 1..=5");
    ensure!(
        entry.content_sha256.len() == 64
            && entry
                .content_sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit()),
        "content_sha256 must be lowercase-or-uppercase sha256 hex"
    );
    Ok(entry)
}

impl Scorer for FileScorer {
    fn score(&self, scenario_id: &str) -> Option<&ScoreEntry> {
        self.entries.get(scenario_id)
    }

    fn source(&self) -> Option<InputFileReport> {
        Some(self.source.clone())
    }
}

/// A batch row before admission.
#[derive(Debug)]
struct BatchLine {
    input_path: PathBuf,
    line_number: usize,
    line: String,
    scenario_id: String,
}

/// Per-input-file provenance in the admission report.
#[derive(Debug, Clone, Serialize)]
pub struct InputFileReport {
    pub path: String,
    pub sha256: String,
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

fn sha256_bytes(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Hash the exact candidate JSONL line a score reviewed, excluding the line
/// ending. Scores are valid only for this exact bytes-level content.
pub fn admission_content_sha256(line: &str) -> String {
    sha256_bytes(line.as_bytes())
}

fn read_input_file(path: &Path) -> Result<(InputFileReport, Vec<BatchLine>)> {
    let bytes =
        fs::read(path).with_context(|| format!("failed to read input {}", path.display()))?;
    let report = InputFileReport {
        path: path.display().to_string(),
        sha256: sha256_bytes(&bytes),
    };
    let text = String::from_utf8(bytes)
        .with_context(|| format!("input {} is not valid UTF-8", path.display()))?;
    let rows = text
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| BatchLine {
            input_path: path.to_path_buf(),
            line_number: index + 1,
            line: line.to_string(),
            scenario_id: record_id(line, RecordKind::Sft)
                .unwrap_or_else(|| format!("<unidentified:{}:{}>", path.display(), index + 1)),
        })
        .collect();
    Ok((report, rows))
}

fn ensure_unique_scenario_ids(rows: &[BatchLine]) -> Result<()> {
    let mut seen = HashSet::new();
    let duplicates: Vec<String> = rows
        .iter()
        .filter(|row| !seen.insert(row.scenario_id.clone()))
        .map(|row| row.scenario_id.clone())
        .collect();
    ensure!(
        duplicates.is_empty(),
        "batch contains duplicate scenario_id values: {}",
        duplicates.join(", ")
    );
    Ok(())
}

fn read_batch(paths: &[PathBuf]) -> Result<(Vec<BatchLine>, Vec<InputFileReport>)> {
    let mut rows = Vec::new();
    let mut files = Vec::new();
    for path in paths {
        let (report, mut file_rows) = read_input_file(path)?;
        files.push(report);
        rows.append(&mut file_rows);
    }
    ensure_unique_scenario_ids(&rows)?;
    Ok((rows, files))
}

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

fn admission_validation_line(line: &str) -> Result<String, serde_json::Error> {
    struct CandidateFields;

    impl<'de> serde::de::Visitor<'de> for CandidateFields {
        type Value = BTreeMap<String, &'de serde_json::value::RawValue>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a candidate JSON object")
        }

        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut fields = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<String, _>()? {
                if fields.insert(key.clone(), value).is_some() {
                    return Err(serde::de::Error::custom(format!(
                        "duplicate candidate field {key:?}"
                    )));
                }
            }
            fields.remove("verification");
            Ok(fields)
        }
    }

    // Keep nested values byte-for-byte for typed deserialization, including
    // duplicate keys that would disappear when parsed into serde_json::Value.
    let mut deserializer = serde_json::Deserializer::from_str(line);
    let fields = serde::Deserializer::deserialize_map(&mut deserializer, CandidateFields)?;
    deserializer.end()?;
    serde_json::to_string(&fields)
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

fn write_jsonl(path: &Path, records: &[SftRecord]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let mut out = String::new();
    for record in records {
        out.push_str(&serde_json::to_string(record)?);
        out.push('\n');
    }
    fs::write(path, out).with_context(|| format!("failed to write {}", path.display()))
}

struct BatchOutcome {
    admitted: Vec<SftRecord>,
    rejected: Vec<SftRecord>,
    rows: BTreeMap<String, RowVerdict>,
    counts: AdmissionCounts,
}

fn row_verdict(decision: Decision, output_written: bool) -> RowVerdict {
    RowVerdict {
        verdict: decision.verdict,
        rule: decision.rule,
        detail: decision.detail,
        rubric_score: decision.rubric_score,
        critical_failure: decision.critical_failure,
        privacy_pass: decision.privacy_pass,
        scorer_id: decision.scorer_id,
        scorer_rationale: decision.scorer_rationale,
        output_written,
        contract_sections_evaluated: contract_sections(),
    }
}

fn empty_rule_counts() -> BTreeMap<String, usize> {
    AdmissionRule::ALL
        .into_iter()
        .map(|rule| (rule.id().to_string(), 0))
        .collect()
}

fn collect_decisions(decisions: Vec<Decision>, input_rows: usize) -> BatchOutcome {
    let mut admitted = Vec::new();
    let mut rejected = Vec::new();
    let mut rows = BTreeMap::new();
    let mut per_rule = empty_rule_counts();
    let mut admitted_count = 0usize;
    let mut rejected_count = 0usize;

    for decision in decisions {
        let output_written = decision.record.is_some();
        match decision.verdict {
            VerificationStatusName::Admitted => {
                admitted_count += 1;
                if let Some(record) = decision.record.clone() {
                    admitted.push(record);
                }
            }
            VerificationStatusName::Rejected => {
                rejected_count += 1;
                if let Some(rule) = decision.rule {
                    *per_rule.entry(rule.id().to_string()).or_insert(0) += 1;
                }
                if let Some(record) = decision.record.clone() {
                    rejected.push(record);
                }
            }
        }
        rows.insert(
            decision.scenario_id.clone(),
            row_verdict(decision, output_written),
        );
    }

    BatchOutcome {
        admitted,
        rejected,
        rows,
        counts: AdmissionCounts {
            input_rows,
            admitted: admitted_count,
            rejected: rejected_count,
            per_rule,
        },
    }
}

fn build_report(
    config: &AdmissionConfig<'_>,
    scorer: &impl Scorer,
    input_files: Vec<InputFileReport>,
    outcome: &mut BatchOutcome,
) -> AdmissionReport {
    AdmissionReport {
        batch: config.batch.to_string(),
        pipeline_version: format!("euthymia-admit {PIPELINE_VERSION}"),
        schema_version: CURRENT_SCHEMA_VERSION,
        contract_version: CONTRACT_VERSION.to_string(),
        contract_sections_evaluated: contract_sections(),
        input_files,
        score_file: scorer.source(),
        counts: outcome.counts.clone(),
        rows: std::mem::take(&mut outcome.rows),
    }
}

fn write_report(path: &Path, report: &AdmissionReport) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let report_json = serde_json::to_string_pretty(report)?
        + "
";
    fs::write(path, report_json).with_context(|| format!("failed to write {}", path.display()))
}

fn normalize_existing_path(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).with_context(|| format!("failed to canonicalize {}", path.display()))
}

fn normalize_output_path(path: &Path) -> Result<PathBuf> {
    let name = path.file_name().context("output must name a file")?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to prepare output directory {}", parent.display()))?;
    match fs::symlink_metadata(path) {
        Ok(_) => normalize_existing_path(path),
        Err(err) if err.kind() == ErrorKind::NotFound => {
            Ok(normalize_existing_path(parent)?.join(name))
        }
        Err(err) => Err(err).with_context(|| format!("failed to inspect {}", path.display())),
    }
}

fn batch_output_paths(config: &AdmissionConfig<'_>) -> (PathBuf, PathBuf) {
    (
        config
            .output_root
            .join("admitted")
            .join(format!("{}.jsonl", config.batch)),
        config
            .output_root
            .join("rejected")
            .join(format!("{}.jsonl", config.batch)),
    )
}

fn ensure_output_paths_safe(
    inputs: &[PathBuf],
    score_file: Option<&InputFileReport>,
    config: &AdmissionConfig<'_>,
) -> Result<()> {
    let (admitted, rejected) = batch_output_paths(config);
    let outputs = [admitted, rejected, config.report_path.to_path_buf()];
    let normalized_inputs = inputs
        .iter()
        .map(PathBuf::as_path)
        .chain(score_file.map(|file| Path::new(&file.path)))
        .map(|path| Ok((path, normalize_existing_path(path)?)))
        .collect::<Result<Vec<_>>>()?;
    let mut normalized_outputs = HashSet::new();
    for output in &outputs {
        let normalized = normalize_output_path(output)?;
        ensure!(
            normalized_outputs.insert(normalized.clone()),
            "admission output paths must not collide: {}",
            output.display()
        );
        for (input, normalized_input) in &normalized_inputs {
            ensure!(
                &normalized != normalized_input,
                "admission output {} would overwrite input {}",
                output.display(),
                input.display()
            );
        }
    }
    Ok(())
}

fn write_outputs(
    config: &AdmissionConfig<'_>,
    report: &AdmissionReport,
    outcome: &BatchOutcome,
) -> Result<AdmissionOutputs> {
    let (admitted_path, rejected_path) = batch_output_paths(config);
    write_jsonl(&admitted_path, &outcome.admitted)?;
    write_jsonl(&rejected_path, &outcome.rejected)?;
    write_report(config.report_path, report)?;
    Ok(AdmissionOutputs {
        admitted: admitted_path,
        rejected: rejected_path,
        report: config.report_path.to_path_buf(),
    })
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
    let mut outcome = collect_decisions(decisions, rows.len());
    let report = build_report(config, scorer, input_files, &mut outcome);
    write_outputs(config, &report, &outcome)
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
