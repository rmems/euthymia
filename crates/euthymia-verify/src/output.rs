use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use euthymia_schema::records::{CONTRACT_VERSION, SftRecordVersioned};
#[cfg(not(unix))]
use same_file::Handle;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

use euthymia_schema::enums::CriticalFailure;
use serde::Serialize;

use super::{AdmissionConfig, AdmissionRule, Decision, InputFileReport, PIPELINE_VERSION};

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
    pub schema_versions: Vec<u32>,
    pub contract_version: String,
    pub contract_sections_declared: Vec<String>,
    pub contract_sections_evaluated: Vec<String>,
    pub input_files: Vec<InputFileReport>,
    pub score_file: Option<InputFileReport>,
    pub import_manifest: Option<InputFileReport>,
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

fn write_jsonl(path: &Path, records: &[SftRecordVersioned]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let mut out = String::new();
    for record in records {
        out.push_str(&serde_json::to_string(record)?);
        out.push('\n');
    }
    write_new_output(path, out.as_bytes())
}

struct BatchOutcome {
    admitted: Vec<SftRecordVersioned>,
    rejected: Vec<SftRecordVersioned>,
    rows: BTreeMap<String, RowVerdict>,
    counts: AdmissionCounts,
    schema_versions: BTreeSet<u32>,
}

fn row_verdict(decision: Decision, output_written: bool) -> RowVerdict {
    let rubric_used = decision.rubric_score.is_some();
    let critical_failure_screened = !matches!(
        decision.rule,
        Some(AdmissionRule::SchemaInvalid | AdmissionRule::PrivacyViolation)
    );
    let evaluated = [
        decision.rule != Some(AdmissionRule::SchemaInvalid),
        critical_failure_screened,
        decision.privacy_pass.is_some(),
        rubric_used,
    ];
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
        contract_sections_evaluated: contract_sections()
            .into_iter()
            .zip(evaluated)
            .filter_map(|(section, evaluated)| evaluated.then_some(section))
            .collect(),
    }
}

fn empty_rule_counts() -> BTreeMap<String, usize> {
    AdmissionRule::ALL
        .into_iter()
        .map(|rule| (rule.id().to_string(), 0))
        .collect()
}

struct DecisionAccumulators {
    admitted: Vec<SftRecordVersioned>,
    rejected: Vec<SftRecordVersioned>,
    rows: BTreeMap<String, RowVerdict>,
    per_rule: BTreeMap<String, usize>,
    admitted_count: usize,
    rejected_count: usize,
    schema_versions: BTreeSet<u32>,
}

impl DecisionAccumulators {
    fn new() -> Self {
        Self {
            admitted: Vec::new(),
            rejected: Vec::new(),
            rows: BTreeMap::new(),
            per_rule: empty_rule_counts(),
            admitted_count: 0,
            rejected_count: 0,
            schema_versions: BTreeSet::new(),
        }
    }
}

fn accumulate_decision(
    accumulators: &mut DecisionAccumulators,
    mut decision: Decision,
) -> Result<()> {
    accumulators.schema_versions.extend(
        decision
            .record
            .as_ref()
            .map(|record| record.schema_version()),
    );
    let output_written = decision.record.is_some();
    match decision.verdict {
        VerificationStatusName::Admitted => {
            accumulators.admitted_count += 1;
            accumulators.admitted.extend(decision.record.take());
        }
        VerificationStatusName::Rejected => {
            accumulators.rejected_count += 1;
            decision.rule.inspect(|rule| {
                *accumulators
                    .per_rule
                    .entry(rule.id().to_string())
                    .or_insert(0) += 1;
            });
            accumulators.rejected.extend(decision.record.take());
        }
    }
    let scenario_id = decision.scenario_id.clone();
    ensure!(
        accumulators
            .rows
            .insert(scenario_id.clone(), row_verdict(decision, output_written))
            .is_none(),
        "duplicate admission report row for {scenario_id}"
    );
    Ok(())
}

fn collect_decisions(decisions: Vec<Decision>, input_rows: usize) -> Result<BatchOutcome> {
    let mut accumulators = DecisionAccumulators::new();
    for decision in decisions {
        accumulate_decision(&mut accumulators, decision)?;
    }
    Ok(BatchOutcome {
        admitted: accumulators.admitted,
        rejected: accumulators.rejected,
        rows: accumulators.rows,
        counts: AdmissionCounts {
            input_rows,
            admitted: accumulators.admitted_count,
            rejected: accumulators.rejected_count,
            per_rule: accumulators.per_rule,
        },
        schema_versions: accumulators.schema_versions,
    })
}

pub(super) struct BatchSources {
    pub(super) input_files: Vec<InputFileReport>,
    pub(super) score_file: Option<InputFileReport>,
    pub(super) import_manifest: Option<InputFileReport>,
}

fn build_report(
    config: &AdmissionConfig<'_>,
    sources: BatchSources,
    outcome: &mut BatchOutcome,
) -> AdmissionReport {
    let sections_evaluated: HashSet<&str> = outcome
        .rows
        .values()
        .flat_map(|row| row.contract_sections_evaluated.iter().map(String::as_str))
        .collect();
    AdmissionReport {
        batch: config.batch.to_string(),
        pipeline_version: format!("euthymia-admit {PIPELINE_VERSION}"),
        schema_versions: outcome.schema_versions.iter().copied().collect(),
        contract_version: CONTRACT_VERSION.to_string(),
        contract_sections_declared: contract_sections(),
        contract_sections_evaluated: contract_sections()
            .into_iter()
            .filter(|section| sections_evaluated.contains(section.as_str()))
            .collect(),
        input_files: sources.input_files,
        score_file: sources.score_file,
        import_manifest: sources.import_manifest,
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
    write_new_output(path, report_json.as_bytes())
}

fn write_new_output(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::File::create_new(path)
        .with_context(|| format!("failed to create fresh admission output {}", path.display()))?
        .write_all(bytes)
        .with_context(|| format!("failed to write {}", path.display()))
}

fn normalize_existing_path(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).with_context(|| format!("failed to canonicalize {}", path.display()))
}

#[cfg(unix)]
type FileIdentity = (u64, u64);
#[cfg(not(unix))]
type FileIdentity = Handle;

#[cfg(unix)]
fn file_identity(_path: &Path, metadata: &fs::Metadata) -> std::io::Result<FileIdentity> {
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
fn file_identity(path: &Path, _metadata: &fs::Metadata) -> std::io::Result<FileIdentity> {
    Handle::from_path(path)
}

fn existing_output_identity(path: &Path) -> Result<Option<FileIdentity>> {
    match fs::metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file(),
                "admission output is not a regular file: {}",
                path.display()
            );
            Ok(Some(file_identity(path, &metadata)?))
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("failed to inspect {}", path.display())),
    }
}

fn output_parent(path: &Path) -> Result<&Path> {
    path.file_name().context("output must name a file")?;
    Ok(path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new(".")))
}

fn normalize_output_path(path: &Path) -> Result<PathBuf> {
    let parent = output_parent(path)?;
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to prepare output directory {}", parent.display()))?;
    match fs::symlink_metadata(path) {
        Ok(_) => normalize_existing_path(path),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(normalize_existing_path(parent)?
            .join(path.file_name().expect("validated by output_parent"))),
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

pub(super) fn ensure_output_paths_safe(
    inputs: &[PathBuf],
    score_file: Option<&InputFileReport>,
    config: &AdmissionConfig<'_>,
) -> Result<()> {
    let (admitted, rejected) = batch_output_paths(config);
    let outputs = [admitted, rejected, config.report_path.to_path_buf()];
    let output_identities = distinct_output_identities(&outputs)?;
    if output_identities.is_empty() {
        return Ok(());
    }
    let inputs = inputs
        .iter()
        .map(PathBuf::as_path)
        .chain(score_file.map(|file| Path::new(&file.path)))
        .chain(config.import_manifest);
    for input in inputs {
        ensure_input_is_distinct(input, &output_identities)?;
    }
    if let Some((_, path)) = output_identities.first() {
        anyhow::bail!("admission output already exists: {}", path.display());
    }
    Ok(())
}

fn distinct_output_identities(outputs: &[PathBuf]) -> Result<Vec<(FileIdentity, &Path)>> {
    let mut normalized_outputs = HashSet::new();
    let mut output_identities = Vec::new();
    for output in outputs {
        let normalized = normalize_output_path(output)?;
        ensure!(
            normalized_outputs.insert(normalized.clone()),
            "admission output paths must not collide: {}",
            output.display()
        );
        if let Some(identity) = existing_output_identity(&normalized)? {
            ensure!(
                !output_identities
                    .iter()
                    .any(|(other, _)| *other == identity),
                "admission output paths must not collide: {}",
                output.display()
            );
            output_identities.push((identity, output.as_path()));
        }
    }
    Ok(output_identities)
}

fn ensure_input_is_distinct(input: &Path, outputs: &[(FileIdentity, &Path)]) -> Result<()> {
    let metadata = fs::metadata(input)
        .with_context(|| format!("failed to inspect input {}", input.display()))?;
    if !metadata.is_file() {
        return Ok(());
    }
    let identity = file_identity(input, &metadata)?;
    if let Some((_, output)) = outputs.iter().find(|(other, _)| *other == identity) {
        anyhow::bail!(
            "admission output {} would overwrite input {}",
            output.display(),
            input.display()
        );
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

pub(super) fn write_batch(
    config: &AdmissionConfig<'_>,
    sources: BatchSources,
    decisions: Vec<Decision>,
) -> Result<AdmissionOutputs> {
    let input_rows = decisions.len();
    let mut outcome = collect_decisions(decisions, input_rows)?;
    let report = build_report(config, sources, &mut outcome);
    write_outputs(config, &report, &outcome)
}
