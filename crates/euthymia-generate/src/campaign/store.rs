use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::plan::{CampaignPlan, batch_count, batch_id};
use crate::{GenerationConfig, utc_now_timestamp};

use super::budget::ensure_reconciled_export_reserve;
use super::state::{
    BatchState, BatchSummary, CAMPAIGN_BATCH_SCHEMA, CAMPAIGN_STATE_SCHEMA, CampaignState,
    InputHashes, LaneStatus, Telemetry,
};
use super::telemetry::{recompute_telemetry, refresh_summary, reset_summary};

fn checkpoints_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("campaign")
}

fn batch_dir(state_dir: &Path, batch_id: &str) -> PathBuf {
    state_dir.join("batches").join(batch_id)
}

/// Held for the full CLI operation so concurrent processes cannot commit
/// campaign checkpoints from the same stale generation or ledger snapshot.
pub struct CampaignLock {
    _file: fs::File,
}

pub fn lock_campaign(state_dir: &Path) -> Result<CampaignLock> {
    fs::create_dir_all(state_dir)
        .with_context(|| format!("failed to create {}", state_dir.display()))?;
    let path = state_dir.join(".campaign.lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("failed to open campaign lock {}", path.display()))?;
    file.lock()
        .with_context(|| format!("failed to lock campaign state {}", path.display()))?;
    Ok(CampaignLock { _file: file })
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
    let bytes = serde_json::to_vec(value)?;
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

fn latest_checkpoint_path(dir: &Path) -> Result<Option<(PathBuf, u64)>> {
    let mut latest: Option<(PathBuf, u64)> = None;
    for entry in fs::read_dir(dir).with_context(|| format!("failed to read {}", dir.display()))? {
        let path = entry?.path();
        if let Some(number) = checkpoint_number(&path)
            && latest.as_ref().is_none_or(|(_, current)| number > *current)
        {
            latest = Some((path, number));
        }
    }
    Ok(latest)
}

fn load_checkpoint<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let bytes = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
    serde_json::from_slice(&bytes)
        .with_context(|| format!("checkpoint {} is invalid JSON", path.display()))
}

fn load_latest<T: for<'de> Deserialize<'de>>(dir: &Path) -> Result<Option<(T, u64)>> {
    if !dir.exists() {
        return Ok(None);
    }
    let Some((path, number)) = latest_checkpoint_path(dir)? else {
        return Ok(None);
    };
    Ok(Some((load_checkpoint(&path)?, number)))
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
                checkpoint_generation: 0,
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

fn validate_resumed_state(
    state: &CampaignState,
    config: &GenerationConfig,
    hashes: &InputHashes,
) -> Result<()> {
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
    Ok(())
}

fn resume_existing_campaign(
    state_dir: &Path,
    config: &GenerationConfig,
    hashes: &InputHashes,
) -> Result<Option<CampaignState>> {
    let Some((mut state, generation)) = load_latest::<CampaignState>(&checkpoints_dir(state_dir))?
    else {
        return Ok(None);
    };
    validate_resumed_state(&state, config, hashes)?;
    state.generation = generation;
    reconcile_with_batch_checkpoints(state_dir, &mut state, config)?;
    Ok(Some(state))
}

fn new_campaign_state(config: &GenerationConfig, hashes: &InputHashes) -> CampaignState {
    CampaignState {
        schema: CAMPAIGN_STATE_SCHEMA.to_string(),
        generation: 0,
        campaign_id: hashes.campaign_id(),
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
    }
}

pub fn initialize_or_load(
    state_dir: &Path,
    config: &GenerationConfig,
    hashes: &InputHashes,
) -> Result<CampaignState> {
    if let Some(state) = resume_existing_campaign(state_dir, config, hashes)? {
        return Ok(state);
    }
    Ok(new_campaign_state(config, hashes))
}

pub fn save_campaign(state_dir: &Path, state: &mut CampaignState) -> Result<()> {
    state.generation += 1;
    write_checkpoint(&checkpoints_dir(state_dir), state.generation, state)?;
    Ok(())
}

fn load_batch_checkpoint(state_dir: &Path, batch_id: &str) -> Result<Option<(BatchState, u64)>> {
    load_latest::<BatchState>(&batch_dir(state_dir, batch_id))
}

pub fn load_batch(state_dir: &Path, batch_id: &str) -> Result<Option<BatchState>> {
    load_batch_checkpoint(state_dir, batch_id).map(|value| value.map(|(batch, _)| batch))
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

/// Commit batch and campaign checkpoints in crash-recoverable order. The batch
/// checkpoint becomes visible first; the campaign checkpoint then records its
/// exact generation, letting resume reconcile only newer batch checkpoints.
pub fn save_batch_progress(
    state_dir: &Path,
    campaign: &mut CampaignState,
    batch: &mut BatchState,
) -> Result<()> {
    save_batch(state_dir, batch)?;
    refresh_summary(campaign, batch);
    save_campaign(state_dir, campaign)
}

fn reconcile_missing_summary(campaign: &mut CampaignState, batch_id: &str) {
    if let Some(summary) = campaign
        .batches
        .iter_mut()
        .find(|summary| summary.batch_id == batch_id)
    {
        reset_summary(summary);
    }
}

fn insert_reconciled_content_hash(
    campaign: &mut CampaignState,
    committed: bool,
    hash: &Option<String>,
    identity: &str,
) -> Result<()> {
    if !(committed && hash.is_some()) {
        return Ok(());
    }
    let Some(hash) = hash.as_ref() else {
        return Ok(());
    };
    if let Some(existing) = campaign
        .normalized_content_index
        .insert(hash.clone(), identity.to_string())
        && existing != identity
    {
        bail!("normalized exact-content hash conflict while reconciling checkpoints: {existing}");
    }
    Ok(())
}

fn reconcile_task_content_hashes(campaign: &mut CampaignState, batch: &BatchState) -> Result<()> {
    for task in &batch.tasks {
        insert_reconciled_content_hash(
            campaign,
            task.procedural_status == LaneStatus::Written,
            &task.procedural_normalized_content_sha256,
            &task.scenario_id,
        )?;
        insert_reconciled_content_hash(
            campaign,
            task.teacher_status == LaneStatus::Imported,
            &task.teacher_normalized_content_sha256,
            &task.teacher_scenario_id,
        )?;
    }
    Ok(())
}

fn reconcile_batch_artifacts(
    campaign: &mut CampaignState,
    batch: &BatchState,
    batch_id: &str,
) -> Result<()> {
    for artifact in &batch.imported_artifacts {
        if let Some(existing) = campaign
            .artifact_index
            .insert(artifact.artifact_sha256.clone(), batch_id.to_string())
            && existing != batch_id
        {
            bail!("artifact hash appears in multiple batch checkpoints");
        }
    }
    Ok(())
}

fn reconcile_one_batch(
    campaign: &mut CampaignState,
    config: &GenerationConfig,
    batch_id: &str,
    batch: Option<BatchState>,
) -> Result<()> {
    let Some(batch) = batch else {
        reconcile_missing_summary(campaign, batch_id);
        return Ok(());
    };
    ensure!(
        batch.schema == CAMPAIGN_BATCH_SCHEMA && batch.campaign_id == campaign.campaign_id,
        "batch checkpoint does not belong to this campaign"
    );
    refresh_summary(campaign, &batch);
    reconcile_task_content_hashes(campaign, &batch)?;
    reconcile_batch_artifacts(campaign, &batch, batch_id)?;
    ensure_reconciled_export_reserve(campaign, config, &batch)
}

fn expected_checkpoint_generation(campaign: &CampaignState, batch_id: &str) -> u64 {
    campaign
        .batches
        .iter()
        .find(|summary| summary.batch_id == batch_id)
        .map(|summary| summary.checkpoint_generation)
        .unwrap_or(0)
}

fn batch_checkpoint_generation(state_dir: &Path, batch_id: &str) -> Result<Option<u64>> {
    let checkpoint_dir = batch_dir(state_dir, batch_id);
    match checkpoint_dir.exists() {
        true => latest_checkpoint_path(&checkpoint_dir)
            .map(|path| path.map(|(_, generation)| generation)),
        false => Ok(None),
    }
}

fn changed_checkpoint_batch(state_dir: &Path, batch_id: &str) -> Result<BatchState> {
    load_batch_checkpoint(state_dir, batch_id)?
        .map(|(batch, _)| batch)
        .ok_or_else(|| anyhow::anyhow!("batch checkpoint {batch_id} disappeared during resume"))
}

fn reconcile_batch_checkpoint(
    state_dir: &Path,
    campaign: &mut CampaignState,
    config: &GenerationConfig,
    batch_id: &str,
) -> Result<()> {
    let expected_generation = expected_checkpoint_generation(campaign, batch_id);
    let checkpoint_generation = batch_checkpoint_generation(state_dir, batch_id)?;
    match (checkpoint_generation, expected_generation) {
        (None, 0) => reconcile_one_batch(campaign, config, batch_id, None),
        (None, _) => bail!("committed batch checkpoint {batch_id} is missing; refusing resume"),
        (Some(generation), expected) if generation != expected => {
            let batch = changed_checkpoint_batch(state_dir, batch_id)?;
            reconcile_one_batch(campaign, config, batch_id, Some(batch))
        }
        (Some(_), _) => Ok(()),
    }
}

fn reconcile_with_batch_checkpoints(
    state_dir: &Path,
    campaign: &mut CampaignState,
    config: &GenerationConfig,
) -> Result<()> {
    let batch_ids: Vec<String> = campaign
        .batches
        .iter()
        .map(|summary| summary.batch_id.clone())
        .collect();
    for batch_id in batch_ids {
        reconcile_batch_checkpoint(state_dir, campaign, config, &batch_id)?;
    }
    recompute_telemetry(campaign);
    Ok(())
}
