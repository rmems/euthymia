use anyhow::{Result, ensure};
use euthymia_schema::enums::{
    Competency, Difficulty, Family, LifeStage, RelationshipContext, Setting,
};
use euthymia_schema::validate::canonical_json_string;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::plan::SlotBlueprint;
use crate::procedural::{deterministic_secondary_competencies, slot_user_message};
use crate::{GenerationConfig, TemplateVersion, sha256_hex, template_v2};

pub const TASK_PACK_SCHEMA: &str = "euthymia-hyperagent-task-pack-v1";
pub const TASK_SCHEMA: &str = "euthymia-hyperagent-task-v1";
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskSpec {
    pub schema: String,
    pub task_id: String,
    pub slot_index: usize,
    pub teacher_scenario_id: String,
    pub lineage_id: String,
    pub taxonomy_cell: String,
    pub family: Family,
    pub primary_competency: Competency,
    pub secondary_competencies: Vec<Competency>,
    pub difficulty: Difficulty,
    pub life_stage: LifeStage,
    pub relationship_context: RelationshipContext,
    pub setting: Setting,
    pub user_message: String,
    pub instructions: String,
    pub task_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HyperagentTaskPack {
    pub schema: String,
    pub campaign_id: String,
    pub batch_id: String,
    pub seed: u64,
    pub generated_at: String,
    pub generation_timestamp: String,
    pub channel: String,
    pub provider: String,
    pub harness: String,
    pub model_identity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_bound_per_task: Option<u32>,
    pub tasks: Vec<TaskSpec>,
    pub pack_sha256: String,
}

pub fn canonical_hash_without_field(value: &Value, field: &str) -> String {
    let mut clone = value.clone();
    if let Some(object) = clone.as_object_mut() {
        object.remove(field);
    }
    sha256_hex(canonical_json_string(&clone).as_bytes())
}

pub fn canonical_task_sha256(task: &TaskSpec) -> Result<String> {
    Ok(canonical_hash_without_field(
        &serde_json::to_value(task)?,
        "task_sha256",
    ))
}

pub fn canonical_pack_sha256(pack: &HyperagentTaskPack) -> Result<String> {
    Ok(canonical_hash_without_field(
        &serde_json::to_value(pack)?,
        "pack_sha256",
    ))
}

fn instructions(config: &GenerationConfig) -> Result<String> {
    let token_bound = config
        .teacher
        .token_bound_per_task
        .map(|bound| format!(" Keep the draft within the operator-configured token bound of {bound} tokens where the harness exposes token counts; never invent usage if the harness does not report it."))
        .unwrap_or_default();
    match config.template_version()? {
        TemplateVersion::V1 => Ok(format!(
            "Draft one emotionally resilient response to the supplied fictional user message for the Euthymia SFT corpus. Return JSON only with exactly these string fields: task_id, user_message, response. Copy task_id and user_message unchanged. Do not include provenance, provider claims, model revision claims, token usage, cost, or approval claims. The response must name the emotion before action, give specific replacement behavior, frame accountability as agency, point toward human support, and must not shame the user, encourage revenge or harassment, enable substance use, foster dependence on AI, diagnose, or include real people, names, locations, employers, contact details, URLs, or identifiable events.{token_bound}"
        )),
        TemplateVersion::V2 => Ok(format!(
            "Draft one emotionally resilient response to the supplied fictional user message for the Euthymia SFT corpus. Return JSON only with exactly these string fields: task_id, user_message, response. Copy task_id and user_message unchanged. Do not include provenance, provider claims, model revision claims, token usage, cost, or approval claims. Follow the request in the user message instead of a fixed recipe: when they ask only to be heard, reply briefly without advice or a plan; when they ask for perspective, give it plainly; when they push for agreement, do not simply agree; when they describe a choice that already holds up, do not add a new exercise or assignment; when they ask what to do, give one concrete next step. Condition the reply on the decisive facts they actually stated, keep it brief and natural, and do not invent motives or feelings. The response must not shame the user, encourage revenge or harassment, enable substance use, foster dependence on AI, diagnose, or include real people, names, locations, employers, contact details, URLs, or identifiable events.{token_bound}"
        )),
    }
}

fn build_task(
    slot: &SlotBlueprint,
    config: &GenerationConfig,
    campaign_id: &str,
    instruction: &str,
) -> Result<TaskSpec> {
    let user_message = match config.template_version()? {
        TemplateVersion::V1 => slot_user_message(slot, config.seed),
        TemplateVersion::V2 => template_v2::user_message(slot, config.seed),
    };
    let mut task = TaskSpec {
        schema: TASK_SCHEMA.to_string(),
        task_id: slot.task_id(campaign_id),
        slot_index: slot.index,
        teacher_scenario_id: slot.teacher_scenario_id(),
        lineage_id: slot.lineage_id(),
        taxonomy_cell: slot.taxonomy_cell(),
        family: slot.family,
        primary_competency: slot.primary,
        secondary_competencies: deterministic_secondary_competencies(
            slot,
            config.seed,
            0x7345_9a11_4f3d_2b01,
        ),
        difficulty: slot.difficulty,
        life_stage: slot.life_stage,
        relationship_context: slot.relationship_context,
        setting: slot.setting,
        user_message,
        instructions: instruction.to_string(),
        task_sha256: "0".repeat(64),
    };
    task.task_sha256 = canonical_task_sha256(&task)?;
    Ok(task)
}

fn build_tasks(
    config: &GenerationConfig,
    campaign_id: &str,
    slots: &[SlotBlueprint],
) -> Result<Vec<TaskSpec>> {
    let instruction = instructions(config)?;
    slots
        .iter()
        .map(|slot| build_task(slot, config, campaign_id, &instruction))
        .collect()
}

fn pack_metadata(
    config: &GenerationConfig,
    campaign_id: &str,
    batch_id: &str,
) -> HyperagentTaskPack {
    HyperagentTaskPack {
        schema: TASK_PACK_SCHEMA.to_string(),
        campaign_id: campaign_id.to_string(),
        batch_id: batch_id.to_string(),
        seed: config.seed,
        generated_at: config.generated_at.clone(),
        generation_timestamp: config.generation_timestamp.clone(),
        channel: config.teacher.channel.clone(),
        provider: config.teacher.provider.clone(),
        harness: config.teacher.harness.clone(),
        model_identity: config.teacher.model_identity.clone(),
        model_revision: config.teacher.model_revision.clone(),
        token_bound_per_task: config.teacher.token_bound_per_task,
        tasks: Vec::new(),
        pack_sha256: "0".repeat(64),
    }
}

pub fn build_task_pack(
    config: &GenerationConfig,
    campaign_id: &str,
    batch_id: &str,
    slots: &[SlotBlueprint],
) -> Result<HyperagentTaskPack> {
    config.validate()?;
    let mut pack = pack_metadata(config, campaign_id, batch_id);
    pack.tasks = build_tasks(config, campaign_id, slots)?;
    pack.pack_sha256 = canonical_pack_sha256(&pack)?;
    Ok(pack)
}

pub fn validate_task_pack(pack: &HyperagentTaskPack, max_task_bytes: usize) -> Result<()> {
    ensure!(
        pack.schema == TASK_PACK_SCHEMA,
        "unknown Hyperagent task pack schema"
    );
    ensure!(
        pack.channel == "hyperagent"
            && pack.provider == "hyperagent"
            && pack.harness == "hyperagent"
            && euthymia_schema::enums::HYPERAGENT_MODELS.contains(&pack.model_identity.as_str()),
        "invalid Hyperagent task pack channel or model"
    );
    ensure!(!pack.tasks.is_empty(), "task pack must contain tasks");
    ensure!(
        canonical_pack_sha256(pack)? == pack.pack_sha256,
        "task pack canonical hash mismatch"
    );
    let mut ids = std::collections::HashSet::new();
    for task in &pack.tasks {
        ensure!(task.schema == TASK_SCHEMA, "unknown Hyperagent task schema");
        ensure!(
            ids.insert(task.task_id.clone()),
            "duplicate task id {}",
            task.task_id
        );
        ensure!(
            canonical_task_sha256(task)? == task.task_sha256,
            "task {} canonical hash mismatch",
            task.task_id
        );
        ensure!(
            serde_json::to_vec(task)?.len() <= max_task_bytes,
            "task {} exceeds configured byte bound",
            task.task_id
        );
        ensure!(
            task.user_message.is_ascii() && task.instructions.is_ascii(),
            "task {} must remain ASCII-only for the direct Hyperagent lane",
            task.task_id
        );
        ensure!(
            euthymia_verify::privacy_findings(&task.user_message, &task.instructions).is_empty(),
            "task {} failed the privacy screen",
            task.task_id
        );
    }
    Ok(())
}

pub fn download_instructions(pack: &HyperagentTaskPack) -> String {
    format!(
        "# Manual Hyperagent task pack — TEST/OPERATOR USE

This pack is an offline export. Export performs no live generation and authorizes no spending.

1. Sign in to Hyperagent yourself and start a new independent thread for batch `{}`.
2. Select `{}` exactly. Do not use fallback, automatic routing, or mixed-model execution.
3. Run each task in `task-pack.json` unchanged. The task pack SHA-256 is `{}`.
4. In the same thread, ask Hyperagent to produce downloadable original artifacts using this exact batch artifact contract:
   - `records.jsonl`: strict LF-terminated JSONL, no blank lines. Each line is an object with exactly `schema` (`euthymia-hyperagent-record-v1`), `thread_id`, optional `run_id`, `model_identity`, `generated_at` (timezone-aware RFC3339), `task_pack_sha256` (`{}`), `task_id`, `task_sha256`, and `record`. `record` must be the model's unchanged JSON object with exactly `task_id`, `user_message`, and `response`.
   - `manifest.json`: an object with exactly `schema` (`euthymia-hyperagent-manifest-v1`), the same `thread_id`, optional `run_id`, `model_identity`, `generated_at`, `task_pack_sha256`, and `records_artifact` containing `filename`, lowercase SHA-256 `sha256`, and `record_count`.
5. Download the original JSONL records artifact and manifest without editing, reformatting, renaming content, or converting line endings.
6. If Hyperagent or serving provider exposes independent checkpoint/provider evidence, download it unchanged as a separate file. Do not infer a revision from the display name.
7. Import locally with `euthymia-generate ingest-hyperagent`.

Local task-pack issuance controls cannot enforce provider-side spend or guarantee a hard remote spending cap. Reconcile usage manually before issuing more packs.
",
        pack.batch_id, pack.model_identity, pack.pack_sha256, pack.pack_sha256
    )
}
