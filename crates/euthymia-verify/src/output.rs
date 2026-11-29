use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use euthymia_schema::records::{CONTRACT_VERSION, CURRENT_SCHEMA_VERSION, SftRecord};

use super::{
    AdmissionConfig, AdmissionCounts, AdmissionOutputs, AdmissionReport, AdmissionRule, Decision,
    InputFileReport, PIPELINE_VERSION, RowVerdict, Scorer, VerificationStatusName,
    contract_sections,
};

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

pub(super) fn ensure_output_paths_safe(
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

pub(super) fn write_batch(
    config: &AdmissionConfig<'_>,
    scorer: &impl Scorer,
    input_files: Vec<InputFileReport>,
    decisions: Vec<Decision>,
) -> Result<AdmissionOutputs> {
    let input_rows = decisions.len();
    let mut outcome = collect_decisions(decisions, input_rows);
    let report = build_report(config, scorer, input_files, &mut outcome);
    write_outputs(config, &report, &outcome)
}
