use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use euthymia_schema::records::SftRecordV2;
use serde::Deserialize;

use crate::GenerationConfig;
use crate::campaign::{BatchState, CampaignState};

pub struct HyperagentIngestInput<'a> {
    pub paths: &'a HyperagentIngestPaths,
    pub config: &'a GenerationConfig,
    pub campaign: &'a CampaignState,
    pub batch: &'a BatchState,
    pub taxonomy_sha256: &'a str,
}

pub const MANIFEST_SCHEMA: &str = "euthymia-hyperagent-manifest-v1";
pub const RECORD_SCHEMA: &str = "euthymia-hyperagent-record-v1";
pub const PROVIDER_EVIDENCE_SCHEMA: &str = "euthymia-hyperagent-provider-evidence-v1";

#[derive(Debug, Clone)]
pub struct HyperagentIngestPaths {
    pub task_pack: PathBuf,
    pub records_jsonl: PathBuf,
    pub manifest: PathBuf,
    pub rights_registry: PathBuf,
    pub provider_evidence: Option<PathBuf>,
}

#[derive(Debug)]
pub struct HyperagentIngestResult {
    pub records: Vec<SftRecordV2>,
    pub report: serde_json::Value,
    pub quarantined: bool,
    pub idempotent_reimport: bool,
    pub rights_training_or_export_approved: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecordsArtifact {
    pub(crate) filename: String,
    pub(crate) sha256: String,
    pub(crate) record_count: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HyperagentManifest {
    pub(crate) schema: String,
    pub(crate) thread_id: String,
    pub(crate) run_id: Option<String>,
    pub(crate) model_identity: String,
    pub(crate) generated_at: String,
    pub(crate) task_pack_sha256: String,
    pub(crate) records_artifact: RecordsArtifact,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GeneratedRecord {
    pub(crate) task_id: String,
    pub(crate) user_message: String,
    pub(crate) response: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HyperagentEnvelope {
    pub(crate) schema: String,
    pub(crate) thread_id: String,
    pub(crate) run_id: Option<String>,
    pub(crate) model_identity: String,
    pub(crate) generated_at: String,
    pub(crate) task_pack_sha256: String,
    pub(crate) task_id: String,
    pub(crate) task_sha256: String,
    pub(crate) record: GeneratedRecord,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderEvidenceFile {
    pub(crate) schema: String,
    pub(crate) provider: String,
    pub(crate) source: String,
    pub(crate) captured_at: String,
    pub(crate) model_identity: String,
    pub(crate) model_revision: Option<String>,
    pub(crate) records_artifact_sha256: Option<String>,
    pub(crate) thread_id: Option<String>,
    pub(crate) run_id: Option<String>,
}

pub(super) fn read_bounded(path: &Path, label: &str, limit: usize) -> Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("{label} {} does not exist", path.display()))?;
    ensure!(metadata.is_file(), "{label} must be a regular file");
    ensure!(
        metadata.len() <= limit as u64,
        "{label} exceeds {limit} bytes"
    );
    fs::read(path).with_context(|| format!("failed to read {label} {}", path.display()))
}

pub(super) fn strict_lf_lines(bytes: &[u8], label: &str) -> Result<Vec<String>> {
    let text =
        String::from_utf8(bytes.to_vec()).with_context(|| format!("{label} is not valid UTF-8"))?;
    ensure!(text.ends_with('\n'), "{label} must end with LF");
    ensure!(!text.contains('\r'), "{label} must be strict LF JSONL");
    ensure!(
        !text.lines().any(|line| line.trim().is_empty()),
        "{label} must not contain blank lines"
    );
    let lines: Vec<_> = text.lines().map(str::to_string).collect();
    ensure!(!lines.is_empty(), "{label} contains no records");
    Ok(lines)
}

pub(super) fn load_json<T: for<'de> Deserialize<'de>>(bytes: &[u8], label: &str) -> Result<T> {
    serde_json::from_slice(bytes).with_context(|| format!("{label} is not valid strict JSON"))
}

pub(super) fn nonempty(value: &str, label: &str) -> Result<()> {
    ensure!(!value.trim().is_empty(), "{label} must be nonempty");
    Ok(())
}
