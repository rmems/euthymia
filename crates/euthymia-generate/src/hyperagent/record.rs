use std::collections::HashSet;

use anyhow::{Result, ensure};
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

use crate::GenerationConfig;
use crate::campaign::{
    BatchState, CampaignState, LaneStatus, normalized_text_hash, register_content_hash,
};
use crate::hyperagent_task::HyperagentTaskPack;
use crate::rights::LoadedRights;

use super::types::{HyperagentEnvelope, HyperagentManifest, ProviderEvidenceFile};

#[derive(Clone, Copy)]
pub(super) struct TeacherRecordContext<'a> {
    pub(super) provider: Option<&'a ProviderEvidenceFile>,
    pub(super) provider_sha256: Option<&'a str>,
    pub(super) rights: &'a LoadedRights,
    pub(super) artifact_sha256: &'a str,
    pub(super) manifest_sha256: &'a str,
    pub(super) config: &'a GenerationConfig,
    pub(super) taxonomy_sha256: &'a str,
    pub(super) run_id: &'a str,
}

fn provider_evidence_v2(
    provider: Option<&ProviderEvidenceFile>,
    provider_sha256: Option<&str>,
) -> Result<Option<ProviderEvidenceV2>> {
    let Some(evidence) = provider else {
        return Ok(None);
    };
    Ok(Some(ProviderEvidenceV2 {
        provider: evidence.provider.clone(),
        source: evidence.source.clone(),
        captured_at: evidence.captured_at.clone(),
        evidence_sha256: provider_sha256
            .ok_or_else(|| anyhow::anyhow!("provider evidence hash missing"))?
            .to_string(),
        thread_id: evidence.thread_id.clone(),
        records_artifact_sha256: evidence.records_artifact_sha256.clone(),
    }))
}

fn teacher_provenance_v2(
    envelope: &HyperagentEnvelope,
    pack: &HyperagentTaskPack,
    manifest: &HyperagentManifest,
    context: &TeacherRecordContext<'_>,
) -> Result<TeacherProvenanceV2> {
    let provider = context.provider;
    Ok(TeacherProvenanceV2 {
        channel: TeacherChannel::Hyperagent,
        task_sha256: envelope.task_sha256.clone(),
        task_pack_sha256: pack.pack_sha256.clone(),
        records_artifact_sha256: context.artifact_sha256.to_string(),
        manifest_sha256: context.manifest_sha256.to_string(),
        thread_id: manifest.thread_id.clone(),
        run_id: envelope.run_id.clone().or_else(|| manifest.run_id.clone()),
        generated_at_timestamp: envelope.generated_at.clone(),
        model_identity: envelope.model_identity.clone(),
        model_revision: provider.and_then(|evidence| evidence.model_revision.clone()),
        provider_evidence: provider_evidence_v2(provider, context.provider_sha256)?,
        rights_evidence_sha256: context.rights.sha256.clone(),
        rights_evidence_source: context
            .rights
            .registry
            .require_generation(context.config)?
            .permissions
            .generation
            .terms_reference
            .clone()
            .ok_or_else(|| anyhow::anyhow!("missing generation terms"))?,
    })
}

struct ProvenanceArtifacts<'a> {
    envelope: &'a HyperagentEnvelope,
    pack: &'a HyperagentTaskPack,
    manifest: &'a HyperagentManifest,
    task: &'a crate::hyperagent_task::TaskSpec,
}

fn provenance_v2(
    artifacts: ProvenanceArtifacts<'_>,
    context: &TeacherRecordContext<'_>,
) -> Result<ProvenanceV2> {
    let config = context.config;
    Ok(ProvenanceV2 {
        generator_kind: GeneratorKind::Teacher,
        generator_id: config.teacher.model_identity.clone(),
        prompt_version: config.prompt_version.clone(),
        generated_at: artifacts.envelope.generated_at[..10].to_string(),
        seed: None,
        generation_surface: GenerationSurface::Hyperagent,
        taxonomy_cell: artifacts.task.taxonomy_cell.clone(),
        taxonomy_sha256: context.taxonomy_sha256.to_string(),
        run_id: context.run_id.to_string(),
        content_sha256: "0".repeat(64),
        teacher: Some(teacher_provenance_v2(
            artifacts.envelope,
            artifacts.pack,
            artifacts.manifest,
            context,
        )?),
    })
}

fn pending_verification() -> VerificationResult {
    VerificationResult {
        status: VerificationStatus::Pending,
        rubric_score: None,
        critical_failure: None,
        privacy_pass: None,
        verified_by: None,
        verified_at: None,
    }
}

fn teacher_record(
    envelope: &HyperagentEnvelope,
    pack: &HyperagentTaskPack,
    manifest: &HyperagentManifest,
    context: TeacherRecordContext<'_>,
) -> Result<SftRecordV2> {
    let task = pack
        .tasks
        .iter()
        .find(|task| task.task_id == envelope.task_id)
        .ok_or_else(|| {
            anyhow::anyhow!("envelope task was not validated before record construction")
        })?;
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
        provenance: provenance_v2(
            ProvenanceArtifacts {
                envelope,
                pack,
                manifest,
                task,
            },
            &context,
        )?,
        contract_version: ContractVersion,
        is_negative_fixture: false,
        expected_rejection: None,
        verification: Some(pending_verification()),
    };
    record.provenance.content_sha256 = canonical_record_content_sha256(&record);
    Ok(record)
}

pub(super) struct RecordBuildInput<'a> {
    pub(super) pack: &'a HyperagentTaskPack,
    pub(super) manifest: &'a HyperagentManifest,
    pub(super) shared: TeacherRecordContext<'a>,
    pub(super) batch: &'a BatchState,
    pub(super) campaign: &'a CampaignState,
}

impl<'a> RecordBuildInput<'a> {
    pub(super) fn build_all(&self, envelopes: &[HyperagentEnvelope]) -> Result<Vec<SftRecordV2>> {
        let validator = RecordValidator::new(RecordKind::Sft)?;
        let mut artifact_content_hashes = HashSet::new();
        envelopes
            .iter()
            .map(|envelope| self.build_one(envelope, &validator, &mut artifact_content_hashes))
            .collect()
    }

    fn build_one(
        &self,
        envelope: &HyperagentEnvelope,
        validator: &RecordValidator,
        artifact_content_hashes: &mut HashSet<String>,
    ) -> Result<SftRecordV2> {
        validate_response_bounds(envelope, self.shared.config)?;
        let record = teacher_record(envelope, self.pack, self.manifest, self.shared)?;
        validate_record_content(&record, envelope, validator)?;
        self.validate_novelty(&record, envelope, artifact_content_hashes)?;
        Ok(record)
    }

    fn validate_novelty(
        &self,
        record: &SftRecordV2,
        envelope: &HyperagentEnvelope,
        artifact_content_hashes: &mut HashSet<String>,
    ) -> Result<()> {
        let task_state = self
            .batch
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
        register_content_hash(self.campaign, &normalized, &record.scenario_id)
    }
}

fn validate_response_bounds(
    envelope: &HyperagentEnvelope,
    config: &GenerationConfig,
) -> Result<()> {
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
    Ok(())
}

fn validate_record_content(
    record: &SftRecordV2,
    envelope: &HyperagentEnvelope,
    validator: &RecordValidator,
) -> Result<()> {
    ensure!(
        canonical_record_content_sha256(record) == record.provenance.content_sha256,
        "content hash mismatch for {}",
        record.scenario_id
    );
    ensure!(
        lexical_critical_failure(record).is_none(),
        "critical-failure screen failed for task {}",
        envelope.task_id
    );
    let line = serde_json::to_string(record)?;
    let errors = validator.validate_line(&line);
    ensure!(
        errors.is_empty(),
        "schema validation failed for {}: {}",
        record.scenario_id,
        errors.join("; ")
    );
    Ok(())
}
