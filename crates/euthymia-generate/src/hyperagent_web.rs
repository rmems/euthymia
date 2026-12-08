//! Native HyperAgent website artifact ingestion. This is an offline import
//! boundary only: no scraping, browser automation, undocumented API use, or
//! live generation. Invalid or unauthorized artifacts fail before any write.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use euthymia_schema::enums::{
    GenerationSurface, GeneratorKind, TeacherChannel, VerificationStatus,
};
use euthymia_schema::records::{
    ContractVersion, ProvenanceV2, ProviderEvidenceV2, SchemaVersionV2, SftRecordV2,
    TeacherProvenanceV2, VerificationResult,
};
use euthymia_schema::validate::canonical_record_content_sha256;
use euthymia_schema::validator::{RecordKind, RecordValidator};
use euthymia_verify::{lexical_critical_failure, privacy_findings};
use serde::Deserialize;
use serde_json::json;

use crate::campaign::{
    BatchState, CampaignState, ImportedArtifactState, LaneStatus, normalized_text_hash,
    register_content_hash,
};
use crate::hyperagent_task::{HyperagentTaskPack, TASK_PACK_SCHEMA, validate_task_pack};
use crate::rights::LoadedRights;
use crate::{GenerationConfig, lowercase_sha256, sha256_hex, valid_timestamp};

pub const MANIFEST_SCHEMA: &str = "euthymia-hyperagent-web-manifest-v1";
pub const RECORD_SCHEMA: &str = "euthymia-hyperagent-web-record-v1";
pub const PROVIDER_EVIDENCE_SCHEMA: &str = "euthymia-hyperagent-web-provider-evidence-v1";

#[derive(Debug, Clone)]
pub struct WebIngestPaths {
    pub task_pack: PathBuf,
    pub records_jsonl: PathBuf,
    pub manifest: PathBuf,
    pub rights_registry: PathBuf,
    pub provider_evidence: Option<PathBuf>,
}

#[derive(Debug)]
pub struct WebIngestResult {
    pub records: Vec<SftRecordV2>,
    pub report: serde_json::Value,
    pub quarantined: bool,
    pub idempotent_reimport: bool,
    pub rights_training_or_export_approved: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordsArtifact {
    filename: String,
    sha256: String,
    record_count: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WebManifest {
    schema: String,
    thread_id: String,
    run_id: Option<String>,
    model_identity: String,
    generated_at: String,
    task_pack_sha256: String,
    records_artifact: RecordsArtifact,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeneratedRecord {
    task_id: String,
    user_message: String,
    response: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WebEnvelope {
    schema: String,
    thread_id: String,
    run_id: Option<String>,
    model_identity: String,
    generated_at: String,
    task_pack_sha256: String,
    task_id: String,
    task_sha256: String,
    record: GeneratedRecord,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderEvidenceFile {
    schema: String,
    provider: String,
    source: String,
    captured_at: String,
    model_identity: String,
    model_revision: Option<String>,
    records_artifact_sha256: Option<String>,
    thread_id: Option<String>,
}

fn read_bounded(path: &Path, label: &str, limit: usize) -> Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("{label} {} does not exist", path.display()))?;
    ensure!(metadata.is_file(), "{label} must be a regular file");
    ensure!(
        metadata.len() <= limit as u64,
        "{label} exceeds {limit} bytes"
    );
    fs::read(path).with_context(|| format!("failed to read {label} {}", path.display()))
}

fn strict_lf_lines(bytes: &[u8], label: &str) -> Result<Vec<String>> {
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

fn load_json<T: for<'de> Deserialize<'de>>(bytes: &[u8], label: &str) -> Result<T> {
    serde_json::from_slice(bytes).with_context(|| format!("{label} is not valid strict JSON"))
}

fn nonempty(value: &str, label: &str) -> Result<()> {
    ensure!(!value.trim().is_empty(), "{label} must be nonempty");
    Ok(())
}

fn validate_provider_evidence(
    bytes: Option<&[u8]>,
    artifact_sha256: &str,
    thread_id: &str,
    expected_model: &str,
    expected_revision: Option<&str>,
) -> Result<(Option<ProviderEvidenceFile>, Option<String>, bool)> {
    let Some(bytes) = bytes else {
        return Ok((None, None, true));
    };
    let evidence_sha256 = sha256_hex(bytes);
    let evidence: ProviderEvidenceFile = load_json(bytes, "independent provider evidence")?;
    ensure!(
        evidence.schema == PROVIDER_EVIDENCE_SCHEMA,
        "unknown independent provider evidence schema"
    );
    nonempty(&evidence.provider, "provider evidence provider")?;
    nonempty(&evidence.source, "provider evidence source")?;
    ensure!(
        valid_timestamp(&evidence.captured_at),
        "provider evidence captured_at must be timezone-aware"
    );
    ensure!(
        evidence.model_identity == expected_model,
        "provider evidence does not name the exact expected model"
    );
    let artifact_bound = evidence
        .records_artifact_sha256
        .as_deref()
        .is_some_and(|digest| digest == artifact_sha256);
    let thread_bound = evidence
        .thread_id
        .as_deref()
        .is_some_and(|thread| thread == thread_id);
    if let Some(digest) = evidence.records_artifact_sha256.as_deref() {
        ensure!(
            lowercase_sha256(digest),
            "provider evidence artifact binding must be lowercase SHA-256"
        );
        ensure!(
            artifact_bound,
            "provider evidence is not bound to the exact records artifact"
        );
    }
    if evidence.thread_id.is_some() {
        ensure!(
            thread_bound,
            "provider evidence is not bound to the exact web thread"
        );
    }
    ensure!(
        artifact_bound || thread_bound,
        "provider evidence must bind the exact thread or records artifact"
    );
    let quarantined = match (evidence.model_revision.as_deref(), expected_revision) {
        (Some(actual), Some(expected)) => {
            ensure!(
                actual == expected,
                "provider evidence revision differs from the pinned registry revision"
            );
            false
        }
        (Some(_), None) => true,
        (None, _) => true,
    };
    Ok((Some(evidence), Some(evidence_sha256), quarantined))
}

fn validate_manifest(
    manifest: &WebManifest,
    pack: &HyperagentTaskPack,
    records_path: &Path,
    artifact_sha256: &str,
    record_count: usize,
) -> Result<()> {
    ensure!(
        manifest.schema == MANIFEST_SCHEMA,
        "unknown web manifest schema"
    );
    nonempty(&manifest.thread_id, "web manifest thread_id")?;
    nonempty(&manifest.model_identity, "web manifest model_identity")?;
    ensure!(
        manifest.model_identity == pack.model_identity,
        "manifest model identity differs from the exported task pack"
    );
    ensure!(
        valid_timestamp(&manifest.generated_at),
        "manifest generation timestamp is not timezone-aware"
    );
    ensure!(
        manifest.task_pack_sha256 == pack.pack_sha256,
        "manifest is not bound to the original task pack hash"
    );
    let actual = records_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow::anyhow!("downloaded JSONL filename must be valid UTF-8"))?;
    ensure!(
        manifest.records_artifact.filename == actual,
        "manifest artifact filename does not match the downloaded JSONL"
    );
    ensure!(
        lowercase_sha256(&manifest.records_artifact.sha256),
        "manifest artifact SHA-256 must be lowercase hex"
    );
    ensure!(
        manifest.records_artifact.sha256 == artifact_sha256,
        "manifest artifact SHA-256 does not match the original bytes"
    );
    ensure!(
        manifest.records_artifact.record_count == record_count,
        "manifest record count does not match the JSONL artifact"
    );
    Ok(())
}

fn validate_envelope(
    envelope: &WebEnvelope,
    line: usize,
    manifest: &WebManifest,
    pack: &HyperagentTaskPack,
) -> Result<()> {
    let label = format!("web records line {line}");
    ensure!(
        envelope.schema == RECORD_SCHEMA,
        "{label} has an unknown schema"
    );
    ensure!(
        envelope.thread_id == manifest.thread_id,
        "{label} thread identity does not match the manifest"
    );
    ensure!(
        envelope.model_identity == pack.model_identity,
        "{label} is a fallback or mixed-model artifact"
    );
    ensure!(
        valid_timestamp(&envelope.generated_at),
        "{label} generation timestamp is not timezone-aware"
    );
    ensure!(
        envelope.task_pack_sha256 == pack.pack_sha256,
        "{label} is not bound to the original task pack hash"
    );
    if let (Some(envelope_run), Some(manifest_run)) = (&envelope.run_id, &manifest.run_id) {
        ensure!(
            envelope_run == manifest_run,
            "{label} run identity does not match the manifest"
        );
    }
    let task = pack
        .tasks
        .iter()
        .find(|task| task.task_id == envelope.task_id)
        .ok_or_else(|| anyhow::anyhow!("{label} names unknown task {}", envelope.task_id))?;
    ensure!(
        envelope.task_sha256 == task.task_sha256,
        "{label} task hash does not match the exported task"
    );
    ensure!(
        envelope.record.task_id == envelope.task_id,
        "{label} generated record task_id mismatch"
    );
    ensure!(
        envelope.record.user_message == task.user_message,
        "{label} generated record user_message was changed"
    );
    ensure!(
        !envelope.record.response.trim().is_empty(),
        "{label} response must be nonempty"
    );
    Ok(())
}

struct TeacherRecordContext<'a> {
    provider: Option<&'a ProviderEvidenceFile>,
    provider_sha256: Option<&'a str>,
    rights: &'a LoadedRights,
    artifact_sha256: &'a str,
    manifest_sha256: &'a str,
    config: &'a GenerationConfig,
    taxonomy_sha256: &'a str,
    run_id: &'a str,
}

fn teacher_record(
    envelope: &WebEnvelope,
    pack: &HyperagentTaskPack,
    manifest: &WebManifest,
    context: TeacherRecordContext<'_>,
) -> Result<SftRecordV2> {
    let provider = context.provider;
    let config = context.config;
    let task = pack
        .tasks
        .iter()
        .find(|task| task.task_id == envelope.task_id)
        .ok_or_else(|| {
            anyhow::anyhow!("envelope task was not validated before record construction")
        })?;
    let provider_v2 = match provider {
        Some(evidence) => Some(ProviderEvidenceV2 {
            provider: evidence.provider.clone(),
            source: evidence.source.clone(),
            captured_at: evidence.captured_at.clone(),
            evidence_sha256: context
                .provider_sha256
                .ok_or_else(|| anyhow::anyhow!("provider evidence hash missing"))?
                .to_string(),
            thread_id: evidence.thread_id.clone(),
            records_artifact_sha256: evidence.records_artifact_sha256.clone(),
        }),
        None => None,
    };
    let rights_source = context
        .rights
        .registry
        .channel("hyperagent_web")
        .ok()
        .and_then(|channel| channel.permissions.generation.terms_reference.clone())
        .unwrap_or_else(|| "exact hyperagent_web rights registry entry".to_string());
    let generated_at = envelope.generated_at[..10].to_string();
    let mut record = SftRecordV2 {
        schema_version: SchemaVersionV2,
        scenario_id: task.teacher_scenario_id.clone(),
        lineage_id: task.lineage_id.clone(),
        family: task.family,
        primary_competency: task.primary_competency,
        secondary_competencies: task.secondary_competencies.clone(),
        difficulty: task.difficulty,
        life_stage: task.life_stage,
        relationship_context: task.relationship_context,
        setting: task.setting,
        user_message: envelope.record.user_message.clone(),
        response: envelope.record.response.clone(),
        provenance: ProvenanceV2 {
            generator_kind: GeneratorKind::Teacher,
            generator_id: config.teacher.model_identity.clone(),
            prompt_version: config.prompt_version.clone(),
            generated_at,
            seed: None,
            generation_surface: GenerationSurface::HyperagentWeb,
            taxonomy_cell: task.taxonomy_cell.clone(),
            taxonomy_sha256: context.taxonomy_sha256.to_string(),
            run_id: context.run_id.to_string(),
            content_sha256: "0".repeat(64),
            teacher: Some(TeacherProvenanceV2 {
                channel: TeacherChannel::HyperagentWeb,
                task_sha256: envelope.task_sha256.clone(),
                task_pack_sha256: pack.pack_sha256.clone(),
                records_artifact_sha256: context.artifact_sha256.to_string(),
                manifest_sha256: context.manifest_sha256.to_string(),
                thread_id: manifest.thread_id.clone(),
                run_id: envelope.run_id.clone().or_else(|| manifest.run_id.clone()),
                generated_at_timestamp: envelope.generated_at.clone(),
                model_identity: envelope.model_identity.clone(),
                model_revision: provider.and_then(|evidence| evidence.model_revision.clone()),
                provider_evidence: provider_v2,
                rights_evidence_sha256: context.rights.sha256.clone(),
                rights_evidence_source: rights_source,
            }),
        },
        contract_version: ContractVersion,
        is_negative_fixture: false,
        expected_rejection: None,
        verification: Some(VerificationResult {
            status: VerificationStatus::Pending,
            rubric_score: None,
            critical_failure: None,
            privacy_pass: None,
            verified_by: None,
            verified_at: None,
        }),
    };
    record.provenance.content_sha256 = canonical_record_content_sha256(&record);
    Ok(record)
}

pub fn load_rights_for_ingest(paths: &WebIngestPaths) -> Result<LoadedRights> {
    crate::rights::load_rights(&paths.rights_registry)
}

pub fn ingest(
    paths: &WebIngestPaths,
    config: &GenerationConfig,
    campaign: &CampaignState,
    batch: &BatchState,
    taxonomy_sha256: &str,
) -> Result<WebIngestResult> {
    let rights = load_rights_for_ingest(paths)?;
    let channel_rights = rights
        .registry
        .require_generation(&config.teacher.channel)?;
    if let Some(expected) = channel_rights.expected_model_identity.as_deref() {
        ensure!(
            expected == config.teacher.model_identity,
            "rights registry expected model identity does not match the owner config"
        );
    }
    if let Some(expected) = channel_rights.expected_model_revision.as_deref() {
        ensure!(
            config.teacher.model_revision.as_deref() == Some(expected),
            "rights registry expected model revision does not match the owner config"
        );
    }
    let pack_bytes = read_bounded(&paths.task_pack, "task pack", config.limits.max_input_bytes)?;
    let pack: HyperagentTaskPack = load_json(&pack_bytes, "task pack")?;
    ensure!(pack.schema == TASK_PACK_SCHEMA, "unknown task pack schema");
    validate_task_pack(&pack, config.limits.max_task_bytes)?;
    ensure!(
        pack.batch_id == batch.batch_id && pack.campaign_id == campaign.campaign_id,
        "task pack does not belong to this campaign batch"
    );
    ensure!(
        batch.exported_artifact_sha256.as_deref() == Some(pack.pack_sha256.as_str()),
        "task pack was not issued through this campaign's checked-point export"
    );
    ensure!(
        batch.rights_snapshot_sha256.as_deref() == Some(rights.sha256.as_str()),
        "import rights registry differs from the checked-point export rights registry"
    );
    ensure!(
        batch.tasks.iter().all(|task| matches!(
            task.teacher_status,
            LaneStatus::Exported | LaneStatus::Imported
        )),
        "cannot import tasks before their checked-point export issuance"
    );
    let records_bytes = read_bounded(
        &paths.records_jsonl,
        "web records artifact",
        config.limits.max_input_bytes,
    )?;
    let artifact_sha256 = sha256_hex(&records_bytes);
    if let Some(existing_batch) = campaign.artifact_index.get(&artifact_sha256) {
        ensure!(
            existing_batch == &batch.batch_id,
            "duplicate artifact hash belongs to a different batch"
        );
        if batch
            .imported_artifacts
            .iter()
            .any(|artifact| artifact.artifact_sha256 == artifact_sha256)
        {
            return Ok(WebIngestResult {
                records: Vec::new(),
                report: json!({"schema":"euthymia-web-ingest-report-v1","status":"idempotent_reimport","artifact_sha256":artifact_sha256}),
                quarantined: batch.quarantined,
                idempotent_reimport: true,
                rights_training_or_export_approved: batch.training_or_export_approved,
            });
        }
    }
    let manifest_bytes = read_bounded(
        &paths.manifest,
        "web manifest",
        config.limits.max_input_bytes,
    )?;
    let manifest_sha256 = sha256_hex(&manifest_bytes);
    let manifest: WebManifest = load_json(&manifest_bytes, "web manifest")?;
    let lines = strict_lf_lines(&records_bytes, "web records artifact")?;
    validate_manifest(
        &manifest,
        &pack,
        &paths.records_jsonl,
        &artifact_sha256,
        lines.len(),
    )?;
    let provider_bytes = paths
        .provider_evidence
        .as_deref()
        .map(|path| read_bounded(path, "provider evidence", config.limits.max_input_bytes))
        .transpose()?;
    let (provider, provider_sha256, quarantined) = validate_provider_evidence(
        provider_bytes.as_deref(),
        &artifact_sha256,
        &manifest.thread_id,
        &config.teacher.model_identity,
        channel_rights
            .expected_model_revision
            .as_deref()
            .or(config.teacher.model_revision.as_deref()),
    )?;
    let mut seen = HashSet::new();
    let mut envelopes = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let envelope: WebEnvelope =
            load_json(line.as_bytes(), &format!("web records line {}", index + 1))?;
        validate_envelope(&envelope, index + 1, &manifest, &pack)?;
        ensure!(
            seen.insert(envelope.task_id.clone()),
            "duplicate task id {} in web artifact",
            envelope.task_id
        );
        envelopes.push(envelope);
    }
    let validator = RecordValidator::new(RecordKind::Sft)?;
    let mut records = Vec::new();
    let mut artifact_content_hashes = std::collections::HashSet::new();
    for envelope in &envelopes {
        ensure!(
            envelope.record.response.len() <= config.limits.max_response_bytes,
            "teacher response exceeds configured byte bound"
        );
        ensure!(
            envelope.record.response.split_whitespace().count() <= config.limits.max_response_words,
            "teacher response exceeds configured word bound"
        );
        ensure!(
            privacy_findings(&envelope.record.user_message, &envelope.record.response).is_empty(),
            "privacy screen failed for task {}",
            envelope.task_id
        );
        let record = teacher_record(
            envelope,
            &pack,
            &manifest,
            TeacherRecordContext {
                provider: provider.as_ref(),
                provider_sha256: provider_sha256.as_deref(),
                rights: &rights,
                artifact_sha256: &artifact_sha256,
                manifest_sha256: &manifest_sha256,
                config,
                taxonomy_sha256,
                run_id: &campaign.campaign_id,
            },
        )?;
        ensure!(
            canonical_record_content_sha256(&record) == record.provenance.content_sha256,
            "content hash mismatch for {}",
            record.scenario_id
        );
        ensure!(
            lexical_critical_failure(&record).is_none(),
            "critical-failure screen failed for task {}",
            envelope.task_id
        );
        let line = serde_json::to_string(&record)?;
        let errors = validator.validate_line(&line);
        ensure!(
            errors.is_empty(),
            "schema validation failed for {}: {}",
            record.scenario_id,
            errors.join("; ")
        );
        let task_state = batch
            .tasks
            .iter()
            .find(|task| task.teacher_scenario_id == record.scenario_id)
            .ok_or_else(|| {
                anyhow::anyhow!("batch state lacks teacher slot for {}", record.scenario_id)
            })?;
        ensure!(
            task_state.teacher_status != LaneStatus::Imported,
            "conflicting re-import for task {}",
            task_state.task_id
        );
        let normalized = normalized_text_hash(&record.user_message, &record.response);
        ensure!(
            artifact_content_hashes.insert(normalized.clone()),
            "duplicate normalized exact content within artifact for task {}",
            envelope.task_id
        );
        register_content_hash(campaign, &normalized, &record.scenario_id)?;
        records.push(record);
    }
    let eligible = rights
        .registry
        .training_or_export_approved(&config.teacher.channel);
    Ok(WebIngestResult {
        report: json!({
            "schema": "euthymia-web-ingest-report-v1",
            "status": if envelopes.len() == pack.tasks.len() { "imported" } else { "partially_imported" },
            "imported_records": records.len(),
            "task_count": pack.tasks.len(),
            "records_artifact_sha256": artifact_sha256,
            "manifest_sha256": manifest_sha256,
            "provider_evidence_sha256": provider_sha256,
            "rights_registry_sha256": rights.sha256,
            "quarantined": quarantined,
            "review_status": "pending",
            "training_eligible": false,
            "export_eligible": false,
            "rights_training_or_export_approved": eligible,
            "note": "raw teacher output is unreviewed and non-trainable until independent admission"
        }),
        records,
        quarantined,
        idempotent_reimport: false,
        rights_training_or_export_approved: eligible,
    })
}

pub struct ImportEvidence {
    pub artifact_sha256: String,
    pub manifest_sha256: String,
    pub provider_sha256: Option<String>,
    pub rights_sha256: String,
    pub quarantined: bool,
    pub training_or_export_approved: bool,
}

pub fn mark_batch_imported(
    batch: &mut BatchState,
    records: &[SftRecordV2],
    campaign: &CampaignState,
    evidence: ImportEvidence,
) -> Result<()> {
    for record in records {
        let normalized = normalized_text_hash(&record.user_message, &record.response);
        register_content_hash(campaign, &normalized, &record.scenario_id)?;
        let task = batch
            .tasks
            .iter_mut()
            .find(|task| task.teacher_scenario_id == record.scenario_id)
            .ok_or_else(|| {
                anyhow::anyhow!("batch state lacks teacher slot for {}", record.scenario_id)
            })?;
        if task.teacher_status == LaneStatus::Imported {
            bail!("conflicting re-import for task {}", task.task_id);
        }
        task.teacher_status = LaneStatus::Imported;
        task.content_sha256 = Some(record.provenance.content_sha256.clone());
        task.normalized_content_sha256 = Some(normalized);
    }
    batch.imported_artifacts.push(ImportedArtifactState {
        artifact_sha256: evidence.artifact_sha256,
        manifest_sha256: evidence.manifest_sha256,
        provider_evidence_sha256: evidence.provider_sha256,
        rights_snapshot_sha256: evidence.rights_sha256,
        quarantined: evidence.quarantined,
        training_or_export_approved: evidence.training_or_export_approved,
        imported_records: records.len(),
    });
    batch.quarantined |= evidence.quarantined;
    batch.training_or_export_approved = batch
        .imported_artifacts
        .iter()
        .all(|artifact| artifact.training_or_export_approved);
    Ok(())
}
