use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::plan::{CampaignPlan, SlotBlueprint, batch_count, batch_id};
use crate::{GenerationConfig, sha256_hex, utc_now_timestamp, valid_timestamp};

pub const CAMPAIGN_STATE_SCHEMA: &str = "euthymia-campaign-state-v1";
pub const CAMPAIGN_BATCH_SCHEMA: &str = "euthymia-campaign-batch-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneStatus {
    Planned,
    Written,
    Exported,
    Imported,
    Rejected,
    Duplicate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskState {
    pub task_id: String,
    pub slot_index: usize,
    pub scenario_id: String,
    pub teacher_scenario_id: String,
    pub lineage_id: String,
    pub taxonomy_cell: String,
    pub family: String,
    pub primary_competency: String,
    pub difficulty: String,
    pub procedural_status: LaneStatus,
    pub teacher_status: LaneStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalized_content_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection_reason: Option<String>,
}

impl TaskState {
    pub fn from_slot(slot: &SlotBlueprint, campaign_id: &str) -> Self {
        Self {
            task_id: slot.task_id(campaign_id),
            slot_index: slot.index,
            scenario_id: slot.scenario_id(),
            teacher_scenario_id: slot.teacher_scenario_id(),
            lineage_id: slot.lineage_id(),
            taxonomy_cell: slot.taxonomy_cell(),
            family: slot.family.as_str().to_string(),
            primary_competency: slot.primary.as_str().to_string(),
            difficulty: serde_json::to_value(slot.difficulty)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_else(|| format!("{:?}", slot.difficulty)),
            procedural_status: LaneStatus::Planned,
            teacher_status: LaneStatus::Planned,
            content_sha256: None,
            normalized_content_sha256: None,
            rejection_reason: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedArtifactState {
    pub artifact_sha256: String,
    pub manifest_sha256: String,
    pub provider_evidence_sha256: Option<String>,
    pub rights_snapshot_sha256: String,
    pub quarantined: bool,
    pub training_or_export_approved: bool,
    pub imported_records: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchState {
    pub schema: String,
    pub generation: u64,
    pub campaign_id: String,
    pub batch_id: String,
    pub slot_start: usize,
    pub slot_end: usize,
    pub tasks: Vec<TaskState>,
    pub exported_artifact_sha256: Option<String>,
    #[serde(default)]
    pub imported_artifacts: Vec<ImportedArtifactState>,
    pub quarantined: bool,
    #[serde(default)]
    pub training_or_export_approved: bool,
    pub rights_snapshot_sha256: Option<String>,
    #[serde(default)]
    pub rejected_artifact_rows: usize,
    #[serde(default)]
    pub duplicate_artifact_rows: usize,
}

impl BatchState {
    pub fn new(campaign_id: &str, batch_id: &str, slots: &[SlotBlueprint]) -> Self {
        Self {
            schema: CAMPAIGN_BATCH_SCHEMA.to_string(),
            generation: 0,
            campaign_id: campaign_id.to_string(),
            batch_id: batch_id.to_string(),
            slot_start: slots.first().map(|slot| slot.index).unwrap_or(0),
            slot_end: slots.last().map(|slot| slot.index + 1).unwrap_or(0),
            tasks: slots
                .iter()
                .map(|slot| TaskState::from_slot(slot, campaign_id))
                .collect(),
            exported_artifact_sha256: None,
            imported_artifacts: Vec::new(),
            quarantined: false,
            training_or_export_approved: false,
            rights_snapshot_sha256: None,
            rejected_artifact_rows: 0,
            duplicate_artifact_rows: 0,
        }
    }

    fn count(&self, select: fn(&TaskState) -> LaneStatus, status: LaneStatus) -> usize {
        self.tasks
            .iter()
            .filter(|task| select(task) == status)
            .count()
    }

    pub fn status(&self) -> &'static str {
        let total = self.tasks.len();
        let imported = self.count(|task| task.teacher_status, LaneStatus::Imported);
        let exported = self.count(|task| task.teacher_status, LaneStatus::Exported);
        let written = self.count(|task| task.procedural_status, LaneStatus::Written);
        if imported == total && total > 0 {
            "imported"
        } else if imported > 0 {
            "partially_imported"
        } else if exported > 0 {
            "exported"
        } else if written > 0 {
            "procedural_written"
        } else if self.rejected_artifact_rows > 0 {
            "rejected"
        } else {
            "planned"
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchSummary {
    pub batch_id: String,
    pub slot_start: usize,
    pub slot_end: usize,
    pub status: String,
    pub task_count: usize,
    #[serde(default)]
    pub attempted: usize,
    pub procedural_written: usize,
    pub exported: usize,
    pub imported: usize,
    pub rejected: usize,
    pub duplicate: usize,
    pub quarantined: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedgerEntry {
    pub sequence: u64,
    pub kind: String,
    pub batch_id: Option<String>,
    pub amount_microcredits: Option<u64>,
    pub currency_unit: String,
    pub source: String,
    pub timestamp: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Telemetry {
    pub planned: usize,
    #[serde(default)]
    pub attempted: usize,
    pub procedural_written: usize,
    pub exported: usize,
    pub imported: usize,
    pub schema_valid: usize,
    pub duplicates: usize,
    pub rejected: usize,
    pub pending_review: usize,
    #[serde(default)]
    pub independently_verified: Option<usize>,
    #[serde(default)]
    pub independently_admitted: Option<usize>,
    pub quota_deficits: BTreeMap<String, usize>,
    pub rejection_reasons: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditEvent {
    pub sequence: u64,
    pub kind: String,
    pub batch_id: Option<String>,
    pub detail: String,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CampaignState {
    pub schema: String,
    pub generation: u64,
    pub campaign_id: String,
    pub config_sha256: String,
    pub template_sha256: String,
    pub taxonomy_sha256: String,
    pub contract_sha256: String,
    pub target_candidates: usize,
    pub batch_size: usize,
    pub batch_count: usize,
    pub created_at: String,
    pub batches: Vec<BatchSummary>,
    pub artifact_index: BTreeMap<String, String>,
    pub normalized_content_index: BTreeMap<String, String>,
    pub ledger: Vec<LedgerEntry>,
    #[serde(default)]
    pub audit_events: Vec<AuditEvent>,
    pub telemetry: Telemetry,
}

pub struct InputHashes {
    pub config_sha256: String,
    pub template_sha256: String,
    pub taxonomy_sha256: String,
    pub contract_sha256: String,
}

impl InputHashes {
    pub fn campaign_id(&self) -> String {
        sha256_hex(
            format!(
                "config:{}\ntemplate:{}\ntaxonomy:{}\ncontract:{}\n",
                self.config_sha256,
                self.template_sha256,
                self.taxonomy_sha256,
                self.contract_sha256
            )
            .as_bytes(),
        )
    }
}

fn checkpoints_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("campaign")
}

fn batch_dir(state_dir: &Path, batch_id: &str) -> PathBuf {
    state_dir.join("batches").join(batch_id)
}

fn write_checkpoint(dir: &Path, generation: u64, value: &impl Serialize) -> Result<PathBuf> {
    fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let final_path = dir.join(format!("checkpoint-{generation:06}.json"));
    ensure!(
        !final_path.exists(),
        "checkpoint {} already exists",
        final_path.display()
    );
    let temporary = dir.join(format!(
        ".checkpoint-{generation:06}.tmp-{}",
        std::process::id()
    ));
    let bytes = serde_json::to_vec_pretty(value)?;
    fs::write(&temporary, bytes)
        .with_context(|| format!("failed to write {}", temporary.display()))?;
    fs::rename(&temporary, &final_path).with_context(|| {
        format!(
            "failed to atomically publish checkpoint {}",
            final_path.display()
        )
    })?;
    Ok(final_path)
}

fn checkpoint_number(path: &Path) -> Option<u64> {
    let name = path.file_name()?.to_str()?;
    let number = name.strip_prefix("checkpoint-")?.strip_suffix(".json")?;
    number.parse().ok()
}

fn load_latest<T: for<'de> Deserialize<'de>>(dir: &Path) -> Result<Option<(T, u64)>> {
    if !dir.exists() {
        return Ok(None);
    }
    let mut latest: Option<(PathBuf, u64)> = None;
    for entry in fs::read_dir(dir).with_context(|| format!("failed to read {}", dir.display()))? {
        let path = entry?.path();
        if let Some(number) = checkpoint_number(&path)
            && latest.as_ref().is_none_or(|(_, current)| number > *current)
        {
            latest = Some((path, number));
        }
    }
    let Some((path, number)) = latest else {
        return Ok(None);
    };
    let bytes = fs::read(&path).with_context(|| format!("failed to read {}", path.display()))?;
    let value = serde_json::from_slice(&bytes)
        .with_context(|| format!("checkpoint {} is invalid JSON", path.display()))?;
    Ok(Some((value, number)))
}

fn initial_summaries(target: usize, batch_size: usize) -> Vec<BatchSummary> {
    (0..batch_count(target, batch_size))
        .map(|index| {
            let start = index * batch_size;
            let end = (start + batch_size).min(target);
            BatchSummary {
                batch_id: batch_id(index + 1),
                slot_start: start,
                slot_end: end,
                status: "planned".to_string(),
                task_count: end - start,
                attempted: 0,
                procedural_written: 0,
                exported: 0,
                imported: 0,
                rejected: 0,
                duplicate: 0,
                quarantined: false,
            }
        })
        .collect()
}

pub fn initialize_or_load(
    state_dir: &Path,
    config: &GenerationConfig,
    hashes: &InputHashes,
) -> Result<CampaignState> {
    if let Some((mut state, generation)) =
        load_latest::<CampaignState>(&checkpoints_dir(state_dir))?
    {
        ensure!(
            state.schema == CAMPAIGN_STATE_SCHEMA,
            "campaign checkpoint has an unknown schema"
        );
        ensure!(
            state.config_sha256 == hashes.config_sha256,
            "configuration changed; create a new campaign or explicit versioned amendment"
        );
        ensure!(
            state.taxonomy_sha256 == hashes.taxonomy_sha256
                && state.template_sha256 == hashes.template_sha256
                && state.contract_sha256 == hashes.contract_sha256,
            "campaign input hashes changed; refusing resume"
        );
        ensure!(
            state
                .ledger
                .iter()
                .all(|entry| entry.currency_unit == config.budget.currency_unit),
            "ledger currency unit does not match owner configuration; refusing resume"
        );
        state.generation = generation;
        reconcile_with_batch_checkpoints(state_dir, &mut state)?;
        return Ok(state);
    }
    let campaign_id = hashes.campaign_id();
    let state = CampaignState {
        schema: CAMPAIGN_STATE_SCHEMA.to_string(),
        generation: 0,
        campaign_id,
        config_sha256: hashes.config_sha256.clone(),
        template_sha256: hashes.template_sha256.clone(),
        taxonomy_sha256: hashes.taxonomy_sha256.clone(),
        contract_sha256: hashes.contract_sha256.clone(),
        target_candidates: config.campaign.target_candidates,
        batch_size: config.campaign.batch_size,
        batch_count: batch_count(
            config.campaign.target_candidates,
            config.campaign.batch_size,
        ),
        created_at: utc_now_timestamp(),
        batches: initial_summaries(
            config.campaign.target_candidates,
            config.campaign.batch_size,
        ),
        artifact_index: BTreeMap::new(),
        normalized_content_index: BTreeMap::new(),
        ledger: Vec::new(),
        audit_events: Vec::new(),
        telemetry: Telemetry {
            planned: config.campaign.target_candidates,
            ..Telemetry::default()
        },
    };
    Ok(state)
}

pub fn save_campaign(state_dir: &Path, state: &mut CampaignState) -> Result<()> {
    state.generation += 1;
    write_checkpoint(&checkpoints_dir(state_dir), state.generation, state)?;
    Ok(())
}

pub fn load_batch(state_dir: &Path, batch_id: &str) -> Result<Option<BatchState>> {
    load_latest::<BatchState>(&batch_dir(state_dir, batch_id))
        .map(|value| value.map(|(batch, _)| batch))
}

pub fn materialize_batch(
    state_dir: &Path,
    campaign: &CampaignState,
    plan: &CampaignPlan,
    batch_id: &str,
) -> Result<BatchState> {
    if let Some(batch) = load_batch(state_dir, batch_id)? {
        ensure!(
            batch.schema == CAMPAIGN_BATCH_SCHEMA && batch.campaign_id == campaign.campaign_id,
            "batch checkpoint does not belong to this campaign"
        );
        return Ok(batch);
    }
    let summary = campaign
        .batches
        .iter()
        .find(|summary| summary.batch_id == batch_id)
        .ok_or_else(|| anyhow::anyhow!("unknown campaign batch {batch_id}"))?;
    let slots = plan.slots(summary.slot_start, summary.slot_end)?;
    Ok(BatchState::new(&campaign.campaign_id, batch_id, &slots))
}

pub fn save_batch(state_dir: &Path, batch: &mut BatchState) -> Result<()> {
    batch.generation += 1;
    write_checkpoint(
        &batch_dir(state_dir, &batch.batch_id),
        batch.generation,
        batch,
    )?;
    Ok(())
}

pub fn refresh_summary(campaign: &mut CampaignState, batch: &BatchState) {
    if let Some(summary) = campaign
        .batches
        .iter_mut()
        .find(|summary| summary.batch_id == batch.batch_id)
    {
        summary.status = batch.status().to_string();
        summary.procedural_written =
            batch.count(|task| task.procedural_status, LaneStatus::Written);
        summary.exported = batch.count(|task| task.teacher_status, LaneStatus::Exported)
            + batch.count(|task| task.teacher_status, LaneStatus::Imported);
        summary.attempted = summary.procedural_written + summary.exported;
        summary.imported = batch.count(|task| task.teacher_status, LaneStatus::Imported);
        summary.rejected = batch.count(|task| task.teacher_status, LaneStatus::Rejected)
            + batch.count(|task| task.procedural_status, LaneStatus::Rejected)
            + batch.rejected_artifact_rows;
        summary.duplicate = batch.count(|task| task.teacher_status, LaneStatus::Duplicate)
            + batch.count(|task| task.procedural_status, LaneStatus::Duplicate)
            + batch.duplicate_artifact_rows;
        summary.quarantined = batch.quarantined;
    }
    recompute_telemetry(campaign);
}

fn recompute_telemetry(campaign: &mut CampaignState) {
    campaign.telemetry.attempted = campaign
        .batches
        .iter()
        .map(|summary| summary.attempted)
        .sum();
    campaign.telemetry.procedural_written = campaign
        .batches
        .iter()
        .map(|summary| summary.procedural_written)
        .sum();
    campaign.telemetry.exported = campaign
        .batches
        .iter()
        .map(|summary| summary.exported)
        .sum();
    campaign.telemetry.imported = campaign
        .batches
        .iter()
        .map(|summary| summary.imported)
        .sum();
    campaign.telemetry.schema_valid =
        campaign.telemetry.procedural_written + campaign.telemetry.imported;
    campaign.telemetry.pending_review = campaign.telemetry.schema_valid;
    campaign.telemetry.rejected = campaign
        .batches
        .iter()
        .map(|summary| summary.rejected)
        .sum();
    campaign.telemetry.duplicates = campaign
        .batches
        .iter()
        .map(|summary| summary.duplicate)
        .sum();
    campaign.telemetry.rejection_reasons.clear();
    for event in &campaign.audit_events {
        if event.kind == "ingest_rejected" || event.kind == "ingest_conflict_rejected" {
            *campaign
                .telemetry
                .rejection_reasons
                .entry(rejection_reason_key(&event.detail).to_string())
                .or_insert(0) += 1;
        }
    }
}

fn reset_summary(summary: &mut BatchSummary) {
    summary.status = "planned".to_string();
    summary.attempted = 0;
    summary.procedural_written = 0;
    summary.exported = 0;
    summary.imported = 0;
    summary.rejected = 0;
    summary.duplicate = 0;
    summary.quarantined = false;
}

fn reconcile_with_batch_checkpoints(state_dir: &Path, campaign: &mut CampaignState) -> Result<()> {
    campaign.artifact_index.clear();
    campaign.normalized_content_index.clear();
    let batch_ids: Vec<String> = campaign
        .batches
        .iter()
        .map(|summary| summary.batch_id.clone())
        .collect();
    for batch_id in batch_ids {
        let Some(batch) = load_batch(state_dir, &batch_id)? else {
            if let Some(summary) = campaign
                .batches
                .iter_mut()
                .find(|summary| summary.batch_id == batch_id)
            {
                reset_summary(summary);
            }
            continue;
        };
        ensure!(
            batch.schema == CAMPAIGN_BATCH_SCHEMA && batch.campaign_id == campaign.campaign_id,
            "batch checkpoint does not belong to this campaign"
        );
        refresh_summary(campaign, &batch);
        for task in &batch.tasks {
            let committed = task.procedural_status == LaneStatus::Written
                || task.teacher_status == LaneStatus::Imported;
            if committed && let Some(hash) = &task.normalized_content_sha256 {
                let identity = if task.teacher_status == LaneStatus::Imported {
                    &task.teacher_scenario_id
                } else {
                    &task.scenario_id
                };
                if let Some(existing) = campaign
                    .normalized_content_index
                    .insert(hash.clone(), identity.clone())
                    && existing != *identity
                {
                    bail!(
                        "normalized exact-content hash conflict while reconciling checkpoints: {existing}"
                    );
                }
            }
        }
        for artifact in &batch.imported_artifacts {
            if let Some(existing) = campaign
                .artifact_index
                .insert(artifact.artifact_sha256.clone(), batch_id.clone())
                && existing != batch_id
            {
                bail!("artifact hash appears in multiple batch checkpoints");
            }
        }
    }
    recompute_telemetry(campaign);
    Ok(())
}

pub fn normalized_text_hash(user_message: &str, response: &str) -> String {
    let normalize = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    sha256_hex(
        serde_json::to_string(&serde_json::json!([
            normalize(user_message),
            normalize(response)
        ]))
        .expect("string pair serializes")
        .as_bytes(),
    )
}

pub fn register_content_hash(
    campaign: &CampaignState,
    normalized_hash: &str,
    identity: &str,
) -> Result<()> {
    if let Some(existing) = campaign.normalized_content_index.get(normalized_hash) {
        if existing == identity {
            return Ok(());
        }
        bail!("normalized exact-content hash conflicts with existing record {existing}");
    }
    Ok(())
}

fn batch_liability_microcredits(campaign: &CampaignState) -> BTreeMap<String, (u128, u128)> {
    let mut totals: BTreeMap<String, (u128, u128)> = BTreeMap::new();
    for entry in &campaign.ledger {
        let Some(batch_id) = &entry.batch_id else {
            continue;
        };
        let totals_entry = totals.entry(batch_id.clone()).or_insert((0, 0));
        match (entry.kind.as_str(), entry.amount_microcredits) {
            ("reserve", Some(amount)) => totals_entry.0 += u128::from(amount),
            ("usage_observed", Some(amount)) => {
                totals_entry.1 += u128::from(amount);
            }
            _ => {}
        }
    }
    totals
}

fn campaign_liability_microcredits(campaign: &CampaignState) -> u128 {
    batch_liability_microcredits(campaign)
        .values()
        .map(|(reserved, observed)| (*reserved).max(*observed))
        .sum()
}

pub fn reserve_export_budget(
    campaign: &mut CampaignState,
    config: &GenerationConfig,
    batch_id: &str,
    task_count: usize,
) -> Result<u64> {
    ensure!(
        !campaign
            .ledger
            .iter()
            .any(|entry| entry.kind == "usage_unknown"
                && !campaign.ledger.iter().any(|later| {
                    later.kind == "reconciliation"
                        && later.sequence > entry.sequence
                        && later.batch_id == entry.batch_id
                })),
        "usage is unknown; reconcile consumption before issuing more task packs"
    );
    let per_task = config
        .budget
        .reserve_per_task_microcredits
        .or(config.budget.estimated_cost_per_task_microcredits)
        .unwrap_or(0);
    let amount = per_task
        .checked_mul(task_count as u64)
        .ok_or_else(|| anyhow::anyhow!("budget reserve overflows u64"))?;
    let existing_reserves: Vec<u64> = campaign
        .ledger
        .iter()
        .filter(|entry| entry.kind == "reserve" && entry.batch_id.as_deref() == Some(batch_id))
        .filter_map(|entry| entry.amount_microcredits)
        .collect();
    match existing_reserves.as_slice() {
        [] => {}
        [existing] if *existing == amount => return Ok(amount),
        _ => bail!(
            "existing budget reserve for batch {batch_id} is missing, duplicated, or inconsistent"
        ),
    }
    let liability = campaign_liability_microcredits(campaign);
    if let Some(ceiling) = config.budget.batch_ceiling_microcredits {
        ensure!(
            amount <= ceiling,
            "batch budget ceiling exceeded: reserve {amount} > ceiling {ceiling} microcredits"
        );
    }
    if let Some(ceiling) = config.budget.campaign_ceiling_microcredits {
        ensure!(
            liability + u128::from(amount) <= u128::from(ceiling),
            "campaign budget ceiling would be exceeded; task-pack issuance stops"
        );
    }
    campaign.ledger.push(LedgerEntry {
        sequence: campaign.ledger.len() as u64 + 1,
        kind: "reserve".to_string(),
        batch_id: Some(batch_id.to_string()),
        amount_microcredits: Some(amount),
        currency_unit: config.budget.currency_unit.clone(),
        source: "owner_configured_estimate".to_string(),
        timestamp: utc_now_timestamp(),
        note: Some(
            "local issuance reserve; manual web execution cannot enforce remote provider spend"
                .to_string(),
        ),
    });
    Ok(amount)
}

pub fn record_audit_event(
    campaign: &mut CampaignState,
    kind: &str,
    batch_id: Option<&str>,
    detail: &str,
    timestamp: &str,
) {
    campaign.audit_events.push(AuditEvent {
        sequence: campaign.audit_events.len() as u64 + 1,
        kind: kind.to_string(),
        batch_id: batch_id.map(str::to_string),
        detail: detail.to_string(),
        timestamp: timestamp.to_string(),
    });
}

pub fn record_retry_refusal(
    campaign: &mut CampaignState,
    batch_id: &str,
    operation: &str,
    currency_unit: &str,
    timestamp: &str,
) {
    campaign.ledger.push(LedgerEntry {
        sequence: campaign.ledger.len() as u64 + 1,
        kind: "retry_refused".to_string(),
        batch_id: Some(batch_id.to_string()),
        amount_microcredits: None,
        currency_unit: currency_unit.to_string(),
        source: "operator_retry_attempt".to_string(),
        timestamp: timestamp.to_string(),
        note: Some(format!(
            "duplicate {operation} retry refused; original artifact/state preserved"
        )),
    });
}

fn validate_usage_input(
    campaign: &CampaignState,
    batch_id: &str,
    currency_unit: &str,
    source: &str,
    timestamp: &str,
) -> Result<()> {
    ensure!(
        campaign
            .batches
            .iter()
            .any(|batch| batch.batch_id == batch_id),
        "unknown campaign batch {batch_id}"
    );
    ensure!(
        !currency_unit.trim().is_empty(),
        "usage currency unit must be nonempty"
    );
    ensure!(!source.trim().is_empty(), "usage source must be nonempty");
    ensure!(
        valid_timestamp(timestamp),
        "usage timestamp must be timezone-aware"
    );
    Ok(())
}

pub fn record_usage(
    campaign: &mut CampaignState,
    batch_id: &str,
    amount_microcredits: Option<u64>,
    currency_unit: &str,
    source: &str,
    timestamp: &str,
) -> Result<()> {
    validate_usage_input(campaign, batch_id, currency_unit, source, timestamp)?;
    if let Some(first) = campaign.ledger.first() {
        ensure!(
            first.currency_unit == currency_unit,
            "usage currency unit does not match campaign ledger"
        );
    }
    campaign.ledger.push(LedgerEntry {
        sequence: campaign.ledger.len() as u64 + 1,
        kind: if amount_microcredits.is_some() {
            "usage_observed"
        } else {
            "usage_unknown"
        }
        .to_string(),
        batch_id: Some(batch_id.to_string()),
        amount_microcredits,
        currency_unit: currency_unit.to_string(),
        source: source.to_string(),
        timestamp: timestamp.to_string(),
        note: None,
    });
    Ok(())
}

pub fn reconcile_usage(
    campaign: &mut CampaignState,
    batch_id: &str,
    currency_unit: &str,
    source: &str,
    timestamp: &str,
) -> Result<()> {
    validate_usage_input(campaign, batch_id, currency_unit, source, timestamp)?;
    campaign.ledger.push(LedgerEntry {
        sequence: campaign.ledger.len() as u64 + 1,
        kind: "reconciliation".to_string(),
        batch_id: Some(batch_id.to_string()),
        amount_microcredits: None,
        currency_unit: currency_unit.to_string(),
        source: source.to_string(),
        timestamp: timestamp.to_string(),
        note: Some("operator reviewed unknown usage; no amount is inferred".to_string()),
    });
    Ok(())
}

fn rejection_reason_key(detail: &str) -> &'static str {
    let detail = detail.to_ascii_lowercase();
    if detail.contains("conflict") || detail.contains("duplicate") {
        "conflict_or_duplicate"
    } else if detail.contains("fallback") || detail.contains("mixed-model") {
        "fallback_or_mixed_model"
    } else if detail.contains("sha-256") || detail.contains("sha256") || detail.contains("hash") {
        "hash_or_artifact_integrity"
    } else if detail.contains("rights") || detail.contains("approval") {
        "rights_or_approval"
    } else if detail.contains("provider evidence") || detail.contains("revision") {
        "provider_or_revision_evidence"
    } else if detail.contains("schema") || detail.contains("unknown field") {
        "schema_validation"
    } else if detail.contains("privacy") {
        "privacy_violation"
    } else if detail.contains("critical failure") || detail.contains("critical-failure") {
        "critical_failure"
    } else if detail.contains("task") || detail.contains("thread") || detail.contains("manifest") {
        "task_or_thread_binding"
    } else {
        "other_validation_failure"
    }
}

pub fn quality_report(
    state_dir: &Path,
    campaign: &CampaignState,
    plan: &CampaignPlan,
    config: &GenerationConfig,
) -> Value {
    let mut procedural_completed = BTreeMap::<String, usize>::new();
    let mut teacher_imported = BTreeMap::<String, usize>::new();
    let mut covered_cells = BTreeMap::<String, BTreeSet<String>>::new();
    let mut quarantined_batches = 0usize;
    let mut unresolved_rights_batches = 0usize;
    for summary in &campaign.batches {
        if let Ok(Some(batch)) = load_batch(state_dir, &summary.batch_id) {
            if batch.quarantined {
                quarantined_batches += 1;
            }
            if batch
                .tasks
                .iter()
                .any(|task| task.teacher_status == LaneStatus::Imported)
                && !batch.training_or_export_approved
            {
                unresolved_rights_batches += 1;
            }
            for task in &batch.tasks {
                if task.procedural_status == LaneStatus::Written {
                    *procedural_completed
                        .entry(task.taxonomy_cell.clone())
                        .or_insert(0) += 1;
                    covered_cells
                        .entry(task.taxonomy_cell.clone())
                        .or_default()
                        .insert(task.lineage_id.clone());
                }
                if task.teacher_status == LaneStatus::Imported {
                    *teacher_imported
                        .entry(task.taxonomy_cell.clone())
                        .or_insert(0) += 1;
                    covered_cells
                        .entry(task.taxonomy_cell.clone())
                        .or_default()
                        .insert(task.lineage_id.clone());
                }
            }
        }
    }
    let mut quota_deficits = BTreeMap::<String, usize>::new();
    let mut quota_targets = BTreeMap::<String, usize>::new();
    for family in &plan.report.families {
        for cell in &family.cells {
            let key = format!("{}/{}", cell.family, cell.primary_competency);
            quota_targets.insert(key.clone(), cell.planned_candidates);
            let completed = covered_cells.get(&key).map_or(0, BTreeSet::len);
            if completed < cell.planned_candidates {
                quota_deficits.insert(key, cell.planned_candidates - completed);
            }
        }
    }
    let unknown_usage_unreconciled = campaign.ledger.iter().any(|entry| {
        entry.kind == "usage_unknown"
            && !campaign.ledger.iter().any(|later| {
                later.kind == "reconciliation"
                    && later.sequence > entry.sequence
                    && later.batch_id == entry.batch_id
            })
    });
    let mut pause_conditions = Vec::new();
    if config.pause_thresholds.pause_on_unknown_usage && unknown_usage_unreconciled {
        pause_conditions.push("unknown_usage_unreconciled");
    }
    if config.pause_thresholds.pause_on_missing_provenance && quarantined_batches > 0 {
        pause_conditions.push("missing_or_unresolved_provenance");
    }
    if config.pause_thresholds.pause_on_unresolved_rights && unresolved_rights_batches > 0 {
        pause_conditions.push("training_or_export_rights_unresolved");
    }
    if config
        .pause_thresholds
        .max_duplicate_events
        .is_some_and(|threshold| campaign.telemetry.duplicates > threshold)
    {
        pause_conditions.push("duplicate_threshold_exceeded");
    }
    if config
        .pause_thresholds
        .max_rejected_candidates
        .is_some_and(|threshold| campaign.telemetry.rejected > threshold)
    {
        pause_conditions.push("rejection_threshold_exceeded");
    }
    if config
        .pause_thresholds
        .max_quarantined_batches
        .is_some_and(|threshold| quarantined_batches > threshold)
    {
        pause_conditions.push("quarantine_threshold_exceeded");
    }
    let pause_recommended = !pause_conditions.is_empty();
    let reserved: u128 = campaign
        .ledger
        .iter()
        .filter(|entry| entry.kind == "reserve")
        .filter_map(|entry| entry.amount_microcredits)
        .map(u128::from)
        .sum();
    let observed: u128 = campaign
        .ledger
        .iter()
        .filter(|entry| entry.kind == "usage_observed")
        .filter_map(|entry| entry.amount_microcredits)
        .map(u128::from)
        .sum();
    let mut rejection_reasons = BTreeMap::<String, usize>::new();
    for event in &campaign.audit_events {
        if event.kind == "ingest_rejected" || event.kind == "ingest_conflict_rejected" {
            *rejection_reasons
                .entry(rejection_reason_key(&event.detail).to_string())
                .or_insert(0) += 1;
        }
    }
    let telemetry_json = serde_json::json!({
        "planned": campaign.telemetry.planned,
        "procedural_written": campaign.telemetry.procedural_written,
        "exported": campaign.telemetry.exported,
        "imported": campaign.telemetry.imported,
        "schema_valid": campaign.telemetry.schema_valid,
        "attempted": campaign.telemetry.attempted,
        "duplicates": campaign.telemetry.duplicates,
        "rejected": campaign.telemetry.rejected,
        "pending_review": campaign.telemetry.pending_review,
        "independently_verified": campaign.telemetry.independently_verified,
        "independently_admitted": campaign.telemetry.independently_admitted,
        "quota_deficits": quota_deficits,
        "rejection_reasons": campaign.telemetry.rejection_reasons,
    });
    serde_json::json!({
        "schema": "euthymia-campaign-quality-report-v1",
        "campaign_id": campaign.campaign_id,
        "telemetry": telemetry_json,
        "batches": &campaign.batches,
        "taxonomy": {
            "targets": quota_targets,
            "procedural_completed": procedural_completed,
            "teacher_imported": teacher_imported,
            "quota_deficits": quota_deficits
        },
        "audit": {
            "events": &campaign.audit_events,
            "ingest_rejected": campaign.audit_events.iter().filter(|event| event.kind == "ingest_rejected").count(),
            "ingest_conflict_rejected": campaign.audit_events.iter().filter(|event| event.kind == "ingest_conflict_rejected").count(),
            "rejection_reasons": rejection_reasons
        },
        "pause": {
            "configured_thresholds": &config.pause_thresholds,
            "recommended": pause_recommended,
            "conditions": pause_conditions
        },
        "novelty": {
            "exact_duplicate_handling": "normalized exact user/response content hashes are indexed across checkpoints; conflicting identities fail closed",
            "near_duplicate_handoff": {
                "schema": "euthymia-dedup-handoff-v1",
                "target_issue": "#20",
                "note": "bounded near-duplicate detection is the downstream dedup/split lane; this campaign report does not invent similarity verdicts"
            }
        },
        "budget": {
            "currency_unit": &config.budget.currency_unit,
            "reserved_microcredits": reserved,
            "observed_microcredits": observed,
            "liability_microcredits": campaign_liability_microcredits(campaign),
            "unknown_usage_events": campaign.ledger.iter().filter(|entry| entry.kind == "usage_unknown").count(),
            "observed_cost_per_imported_candidate_ratio": if campaign.telemetry.imported > 0 && observed > 0 { serde_json::json!({"observed_microcredits": observed, "imported_candidates": campaign.telemetry.imported, "completeness": "operator-reported observations only; not certified total cost"}) } else { serde_json::Value::Null },
            "cost_per_admitted_microcredits": null,
            "remote_spend_cap_note": "manual HyperAgent website execution cannot enforce provider-side spend; local controls limit task-pack issuance only",
            "ledger": &campaign.ledger
        },
        "admission_note": "candidate validation is distinct from independent behavioral admission; admitted counts are never invented"
    })
}
