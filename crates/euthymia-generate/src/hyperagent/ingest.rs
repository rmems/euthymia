use anyhow::{Result, bail, ensure};
use euthymia_schema::records::SftRecordV2;
use serde_json::json;

use crate::campaign::{
    BatchState, CampaignState, ImportedArtifactState, LaneStatus, normalized_text_hash,
    register_content_hash,
};
use crate::hyperagent_task::HyperagentTaskPack;
use crate::rights::LoadedRights;
use crate::sha256_hex;

use super::record::{RecordBuildInput, TeacherRecordContext};
use super::types::{
    HyperagentEnvelope, HyperagentIngestInput, HyperagentIngestPaths, HyperagentIngestResult,
    HyperagentManifest, ProviderEvidenceFile, read_bounded, strict_lf_lines,
};
use super::validate::{
    ValidatedProviderEvidence, load_checked_pack, load_manifest, load_provider_evidence,
    parse_envelopes,
};

pub fn load_rights_for_ingest(paths: &HyperagentIngestPaths) -> Result<LoadedRights> {
    crate::rights::load_rights(&paths.rights_registry)
}

fn idempotent_reimport(
    campaign: &CampaignState,
    batch: &BatchState,
    prepared: &PreparedArtifact,
    metadata: &ArtifactMetadata,
) -> Result<Option<HyperagentIngestResult>> {
    let artifact_sha256 = prepared.artifact_sha256.as_str();
    let Some(existing_batch) = campaign.artifact_index.get(artifact_sha256) else {
        return Ok(None);
    };
    ensure!(
        existing_batch == &batch.batch_id,
        "duplicate artifact hash belongs to a different batch"
    );
    let Some(existing) = batch
        .imported_artifacts
        .iter()
        .find(|artifact| artifact.artifact_sha256 == artifact_sha256)
    else {
        return Ok(None);
    };
    ensure!(
        existing.manifest_sha256 == metadata.manifest_sha256,
        "idempotent re-import manifest digest conflicts with the committed import"
    );
    ensure!(
        existing.provider_evidence_sha256 == metadata.provider_sha256,
        "idempotent re-import provider evidence digest conflicts with the committed import"
    );
    ensure!(
        existing.rights_snapshot_sha256 == prepared.rights_sha256,
        "idempotent re-import rights digest conflicts with the committed import"
    );
    Ok(Some(HyperagentIngestResult {
        records: Vec::new(),
        report: json!({
            "schema":"euthymia-hyperagent-ingest-report-v1",
            "channel":prepared.pack.channel,
            "model_identity":prepared.pack.model_identity,
            "status":"idempotent_reimport",
            "artifact_sha256":artifact_sha256,
            "manifest_sha256":metadata.manifest_sha256,
            "provider_evidence_sha256":metadata.provider_sha256,
            "rights_registry_sha256":prepared.rights_sha256
        }),
        quarantined: batch.quarantined,
        idempotent_reimport: true,
        rights_training_or_export_approved: batch.training_or_export_approved,
    }))
}

struct IngestReportInput<'a> {
    pack: &'a HyperagentTaskPack,
    manifest: &'a HyperagentManifest,
    imported_records: usize,
    task_count: usize,
    complete: bool,
    artifact_sha256: &'a str,
    manifest_sha256: &'a str,
    provider_sha256: Option<&'a str>,
    rights_sha256: &'a str,
    quarantined: bool,
    eligible: bool,
}

fn ingest_report(input: IngestReportInput<'_>) -> serde_json::Value {
    json!({
        "schema": "euthymia-hyperagent-ingest-report-v1",
        "channel": input.pack.channel,
        "model_identity": input.pack.model_identity,
        "task_pack_sha256": input.pack.pack_sha256,
        "thread_id": input.manifest.thread_id,
        "run_id": input.manifest.run_id,
        "generated_at": input.manifest.generated_at,
        "status": if input.complete { "imported" } else { "partially_imported" },
        "imported_records": input.imported_records,
        "task_count": input.task_count,
        "records_artifact_sha256": input.artifact_sha256,
        "manifest_sha256": input.manifest_sha256,
        "provider_evidence_sha256": input.provider_sha256,
        "rights_registry_sha256": input.rights_sha256,
        "quarantined": input.quarantined,
        "review_status": "pending",
        "training_eligible": false,
        "export_eligible": false,
        "rights_training_or_export_approved": input.eligible,
        "note": "raw teacher output is unreviewed and non-trainable until independent admission"
    })
}

struct PreparedArtifact {
    eligible: bool,
    rights_sha256: String,
    terms_reference: String,
    pack: HyperagentTaskPack,
    artifact_sha256: String,
    lines: Vec<String>,
}

struct ArtifactMetadata {
    manifest: HyperagentManifest,
    manifest_sha256: String,
    provider: Option<ProviderEvidenceFile>,
    provider_sha256: Option<String>,
    quarantined: bool,
    envelopes: Vec<HyperagentEnvelope>,
}

fn prepare_artifact(input: &HyperagentIngestInput<'_>) -> Result<PreparedArtifact> {
    let rights = load_rights_for_ingest(input.paths)?;
    let permissions = &rights
        .registry
        .require_generation(input.config)?
        .permissions;
    let terms_reference = permissions
        .generation
        .terms_reference
        .clone()
        .ok_or_else(|| anyhow::anyhow!("missing generation terms"))?;
    let eligible = permissions.training_or_export_approved();
    let pack = load_checked_pack(input, &rights)?;
    let records_bytes = read_bounded(
        &input.paths.records_jsonl,
        "hyperagent records artifact",
        input.config.limits.max_input_bytes,
    )?;
    let artifact_sha256 = sha256_hex(&records_bytes);
    let lines = strict_lf_lines(&records_bytes, "hyperagent records artifact")?;
    Ok(PreparedArtifact {
        eligible,
        rights_sha256: rights.sha256,
        terms_reference,
        pack,
        artifact_sha256,
        lines,
    })
}

fn artifact_metadata(
    input: &HyperagentIngestInput<'_>,
    prepared: &PreparedArtifact,
) -> Result<ArtifactMetadata> {
    let (mut manifest, manifest_sha256) = load_manifest(
        input,
        &prepared.pack,
        &prepared.artifact_sha256,
        &prepared.lines,
    )?;
    let envelopes = parse_envelopes(&prepared.lines, &manifest, &prepared.pack)?;
    // Parsing verifies that records agree when the original manifest omits the run ID.
    if manifest.run_id.is_none() {
        manifest.run_id = envelopes
            .first()
            .and_then(|envelope| envelope.run_id.clone());
    }
    let provider = load_provider_evidence(input, &prepared.artifact_sha256, &manifest)?;
    let ValidatedProviderEvidence {
        evidence,
        evidence_sha256,
        exact_artifact_binding,
        quarantined,
    } = provider;
    Ok(ArtifactMetadata {
        manifest,
        manifest_sha256,
        provider: evidence.filter(|_| exact_artifact_binding),
        provider_sha256: evidence_sha256,
        quarantined,
        envelopes,
    })
}

fn build_teacher_records(
    input: &HyperagentIngestInput<'_>,
    prepared: &PreparedArtifact,
    metadata: &ArtifactMetadata,
) -> Result<Vec<SftRecordV2>> {
    let shared = TeacherRecordContext {
        provider: metadata.provider.as_ref(),
        provider_sha256: metadata.provider_sha256.as_deref(),
        rights_sha256: &prepared.rights_sha256,
        terms_reference: &prepared.terms_reference,
        artifact_sha256: &prepared.artifact_sha256,
        manifest_sha256: &metadata.manifest_sha256,
        config: input.config,
        taxonomy_sha256: input.taxonomy_sha256,
        run_id: &input.campaign.campaign_id,
    };
    RecordBuildInput {
        pack: &prepared.pack,
        manifest: &metadata.manifest,
        shared,
        batch: input.batch,
        campaign: input.campaign,
    }
    .build_all(&metadata.envelopes)
}

fn ingest_result(
    prepared: &PreparedArtifact,
    metadata: &ArtifactMetadata,
    records: Vec<SftRecordV2>,
) -> HyperagentIngestResult {
    let eligible = prepared.eligible;
    let report = ingest_report(IngestReportInput {
        pack: &prepared.pack,
        manifest: &metadata.manifest,
        imported_records: records.len(),
        task_count: prepared.pack.tasks.len(),
        complete: metadata.envelopes.len() == prepared.pack.tasks.len(),
        artifact_sha256: &prepared.artifact_sha256,
        manifest_sha256: &metadata.manifest_sha256,
        provider_sha256: metadata.provider_sha256.as_deref(),
        rights_sha256: &prepared.rights_sha256,
        quarantined: metadata.quarantined,
        eligible,
    });
    HyperagentIngestResult {
        report,
        records,
        quarantined: metadata.quarantined,
        idempotent_reimport: false,
        rights_training_or_export_approved: eligible,
    }
}

pub fn ingest(input: HyperagentIngestInput<'_>) -> Result<HyperagentIngestResult> {
    let prepared = prepare_artifact(&input)?;
    let metadata = artifact_metadata(&input, &prepared)?;
    if let Some(result) = idempotent_reimport(input.campaign, input.batch, &prepared, &metadata)? {
        return Ok(result);
    }
    let records = build_teacher_records(&input, &prepared, &metadata)?;
    Ok(ingest_result(&prepared, &metadata, records))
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
        task.teacher_content_sha256 = Some(record.provenance.content_sha256.clone());
        task.teacher_normalized_content_sha256 = Some(normalized);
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
