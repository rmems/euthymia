use std::collections::HashSet;
use std::path::Path;

use anyhow::{Result, ensure};

use crate::campaign::LaneStatus;
use crate::hyperagent_task::{HyperagentTaskPack, TASK_PACK_SCHEMA, validate_task_pack};
use crate::rights::LoadedRights;
use crate::{GenerationConfig, lowercase_sha256, sha256_hex, valid_timestamp};

use super::types::{
    MANIFEST_SCHEMA, PROVIDER_EVIDENCE_SCHEMA, ProviderEvidenceFile, RECORD_SCHEMA, WebEnvelope,
    WebIngestInput, WebManifest, load_json, nonempty, read_bounded,
};

struct ProviderEvidenceRequest<'a> {
    bytes: Option<&'a [u8]>,
    artifact_sha256: &'a str,
    thread_id: &'a str,
    run_id: Option<&'a str>,
    expected_model: &'a str,
    expected_revision: Option<&'a str>,
}

fn validate_provider_core(evidence: &ProviderEvidenceFile, expected_model: &str) -> Result<()> {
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
    Ok(())
}

pub(super) struct ValidatedProviderEvidence {
    pub(super) evidence: Option<ProviderEvidenceFile>,
    pub(super) evidence_sha256: Option<String>,
    pub(super) exact_artifact_binding: bool,
    pub(super) quarantined: bool,
}

fn validate_provider_binding(
    evidence: &ProviderEvidenceFile,
    request: &ProviderEvidenceRequest<'_>,
) -> Result<bool> {
    let artifact_bound = if let Some(digest) = evidence.records_artifact_sha256.as_deref() {
        ensure!(
            lowercase_sha256(digest),
            "provider evidence artifact binding must be lowercase SHA-256"
        );
        ensure!(
            digest == request.artifact_sha256,
            "provider evidence is not bound to the exact records artifact"
        );
        true
    } else {
        false
    };
    if let Some(thread) = evidence.thread_id.as_deref() {
        ensure!(
            thread == request.thread_id,
            "provider evidence is not bound to the exact web thread"
        );
    }
    if let Some(run) = evidence.run_id.as_deref() {
        ensure!(
            Some(run) == request.run_id,
            "provider evidence is not bound to the exact web run"
        );
    }
    Ok(artifact_bound)
}

fn provider_revision_quarantined(
    evidence: &ProviderEvidenceFile,
    expected_revision: Option<&str>,
) -> Result<bool> {
    match (evidence.model_revision.as_deref(), expected_revision) {
        (Some(actual), Some(expected)) => {
            ensure!(
                actual == expected,
                "provider evidence revision differs from the pinned registry revision"
            );
            Ok(false)
        }
        (Some(_), None) | (None, _) => Ok(true),
    }
}

fn validate_provider_evidence(
    request: ProviderEvidenceRequest<'_>,
) -> Result<ValidatedProviderEvidence> {
    let Some(bytes) = request.bytes else {
        return Ok(ValidatedProviderEvidence {
            evidence: None,
            evidence_sha256: None,
            exact_artifact_binding: false,
            quarantined: true,
        });
    };
    let evidence_sha256 = sha256_hex(bytes);
    let evidence: ProviderEvidenceFile = load_json(bytes, "independent provider evidence")?;
    validate_provider_core(&evidence, request.expected_model)?;
    let exact_artifact_binding = validate_provider_binding(&evidence, &request)?;
    let revision_quarantined = provider_revision_quarantined(&evidence, request.expected_revision)?;
    Ok(ValidatedProviderEvidence {
        evidence: Some(evidence),
        evidence_sha256: Some(evidence_sha256),
        exact_artifact_binding,
        quarantined: revision_quarantined || !exact_artifact_binding,
    })
}

struct ManifestValidation<'a> {
    manifest: &'a WebManifest,
    pack: &'a HyperagentTaskPack,
    records_path: &'a Path,
    artifact_sha256: &'a str,
    record_count: usize,
}

fn validate_manifest(input: ManifestValidation<'_>) -> Result<()> {
    let manifest = input.manifest;
    ensure!(
        manifest.schema == MANIFEST_SCHEMA,
        "unknown web manifest schema"
    );
    nonempty(&manifest.thread_id, "web manifest thread_id")?;
    nonempty(&manifest.model_identity, "web manifest model_identity")?;
    ensure!(
        manifest.model_identity == input.pack.model_identity,
        "manifest model identity differs from the exported task pack"
    );
    ensure!(
        valid_timestamp(&manifest.generated_at),
        "manifest generation timestamp is not timezone-aware"
    );
    ensure!(
        manifest.task_pack_sha256 == input.pack.pack_sha256,
        "manifest is not bound to the original task pack hash"
    );
    validate_manifest_artifact(input)
}

fn validate_manifest_artifact(input: ManifestValidation<'_>) -> Result<()> {
    let manifest = input.manifest;
    let actual = input
        .records_path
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
        manifest.records_artifact.sha256 == input.artifact_sha256,
        "manifest artifact SHA-256 does not match the original bytes"
    );
    ensure!(
        manifest.records_artifact.record_count == input.record_count,
        "manifest record count does not match the JSONL artifact"
    );
    Ok(())
}

fn validate_envelope_identity(
    envelope: &WebEnvelope,
    label: &str,
    manifest: &WebManifest,
    pack: &HyperagentTaskPack,
) -> Result<()> {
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
    Ok(())
}

fn validate_envelope_task(
    envelope: &WebEnvelope,
    label: &str,
    pack: &HyperagentTaskPack,
) -> Result<()> {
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

fn validate_envelope(
    envelope: &WebEnvelope,
    line: usize,
    manifest: &WebManifest,
    pack: &HyperagentTaskPack,
) -> Result<()> {
    let label = format!("web records line {line}");
    validate_envelope_identity(envelope, &label, manifest, pack)?;
    validate_envelope_task(envelope, &label, pack)
}

pub(super) fn validate_channel_rights(
    config: &GenerationConfig,
    rights: &LoadedRights,
) -> Result<()> {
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
    Ok(())
}

pub(super) fn load_checked_pack(
    input: &WebIngestInput<'_>,
    rights: &LoadedRights,
) -> Result<HyperagentTaskPack> {
    let config = input.config;
    let batch = input.batch;
    let pack_bytes = read_bounded(
        &input.paths.task_pack,
        "task pack",
        config.limits.max_input_bytes,
    )?;
    let pack: HyperagentTaskPack = load_json(&pack_bytes, "task pack")?;
    ensure!(pack.schema == TASK_PACK_SCHEMA, "unknown task pack schema");
    validate_task_pack(&pack, config.limits.max_task_bytes)?;
    ensure!(
        pack.batch_id == batch.batch_id && pack.campaign_id == input.campaign.campaign_id,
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
    Ok(pack)
}

pub(super) fn load_manifest(
    input: &WebIngestInput<'_>,
    pack: &HyperagentTaskPack,
    artifact_sha256: &str,
    lines: &[String],
) -> Result<(WebManifest, String)> {
    let manifest_bytes = read_bounded(
        &input.paths.manifest,
        "web manifest",
        input.config.limits.max_input_bytes,
    )?;
    let manifest_sha256 = sha256_hex(&manifest_bytes);
    let manifest: WebManifest = load_json(&manifest_bytes, "web manifest")?;
    validate_manifest(ManifestValidation {
        manifest: &manifest,
        pack,
        records_path: &input.paths.records_jsonl,
        artifact_sha256,
        record_count: lines.len(),
    })?;
    Ok((manifest, manifest_sha256))
}

pub(super) fn load_provider_evidence(
    input: &WebIngestInput<'_>,
    rights: &LoadedRights,
    artifact_sha256: &str,
    manifest: &WebManifest,
) -> Result<ValidatedProviderEvidence> {
    let config = input.config;
    let provider_bytes = input
        .paths
        .provider_evidence
        .as_deref()
        .map(|path| read_bounded(path, "provider evidence", config.limits.max_input_bytes))
        .transpose()?;
    let registry_revision = rights
        .registry
        .channel(&config.teacher.channel)?
        .expected_model_revision
        .as_deref();
    validate_provider_evidence(ProviderEvidenceRequest {
        bytes: provider_bytes.as_deref(),
        artifact_sha256,
        thread_id: &manifest.thread_id,
        run_id: manifest.run_id.as_deref(),
        expected_model: &config.teacher.model_identity,
        expected_revision: registry_revision.or(config.teacher.model_revision.as_deref()),
    })
}

pub(super) fn parse_envelopes(
    lines: &[String],
    manifest: &WebManifest,
    pack: &HyperagentTaskPack,
) -> Result<Vec<WebEnvelope>> {
    let mut seen = HashSet::new();
    let mut envelopes = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let envelope: WebEnvelope =
            load_json(line.as_bytes(), &format!("web records line {}", index + 1))?;
        validate_envelope(&envelope, index + 1, manifest, pack)?;
        ensure!(
            seen.insert(envelope.task_id.clone()),
            "duplicate task id {} in web artifact",
            envelope.task_id
        );
        envelopes.push(envelope);
    }
    Ok(envelopes)
}
