use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use euthymia_generate::GenerationConfig;
use euthymia_generate::campaign::{
    BatchState, CampaignState, InputHashes, LaneStatus, initialize_or_load, load_batch,
    refresh_summary, save_batch, save_campaign,
};
use euthymia_generate::plan::build_plan;
use euthymia_generate::sha256_hex;
use euthymia_generate::taxonomy::load_taxonomy;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn config(target: usize, batch_size: usize) -> GenerationConfig {
    let mut config = GenerationConfig::default();
    config.campaign.target_candidates = target;
    config.campaign.batch_size = batch_size;
    config
}

fn hashes() -> InputHashes {
    InputHashes {
        config_sha256: "a".repeat(64),
        template_sha256: "b".repeat(64),
        taxonomy_sha256: "c".repeat(64),
        contract_sha256: "d".repeat(64),
    }
}

fn checkpoint_bytes(root: &Path) -> u64 {
    let mut total = 0;
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            total += checkpoint_bytes(&path);
        } else if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("checkpoint-"))
        {
            total += fs::metadata(path).unwrap().len();
        }
    }
    total
}

fn campaign_memory_approximation(campaign: &CampaignState) -> usize {
    let mut bytes = std::mem::size_of_val(campaign);
    for summary in &campaign.batches {
        bytes += std::mem::size_of_val(summary)
            + summary.batch_id.capacity()
            + summary.status.capacity();
    }
    for (hash, batch) in &campaign.artifact_index {
        bytes += hash.capacity() + batch.capacity() + 48;
    }
    for (hash, identity) in &campaign.normalized_content_index {
        bytes += hash.capacity() + identity.capacity() + 48;
    }
    bytes
}

fn create_synthetic_state(
    target: usize,
    batch_size: usize,
    root: &Path,
) -> (GenerationConfig, InputHashes) {
    let config = config(target, batch_size);
    config.validate().unwrap();
    let taxonomy = load_taxonomy(&config, &workspace_root()).unwrap();
    let plan = build_plan(&taxonomy, target, batch_size, config.seed).unwrap();
    let hashes = hashes();
    let state_dir = root.join("state");
    let mut campaign = initialize_or_load(&state_dir, &config, &hashes).unwrap();
    for summary in campaign.batches.clone() {
        let slots = plan.slots(summary.slot_start, summary.slot_end).unwrap();
        let mut batch = BatchState::new(&campaign.campaign_id, &summary.batch_id, &slots);
        for task in &mut batch.tasks {
            let hash = sha256_hex(task.task_id.as_bytes());
            task.procedural_status = LaneStatus::Written;
            task.procedural_content_sha256 = Some(hash.clone());
            task.procedural_normalized_content_sha256 = Some(hash.clone());
            campaign
                .normalized_content_index
                .insert(hash, task.scenario_id.clone());
        }
        save_batch(&state_dir, &mut batch).unwrap();
        refresh_summary(&mut campaign, &batch);
    }
    save_campaign(&state_dir, &mut campaign).unwrap();
    (config, hashes)
}

fn full_scan_resume_lower_bound(state_dir: &Path, campaign: &CampaignState) -> (u128, usize) {
    let start = Instant::now();
    let mut rows = 0usize;
    let mut content_index = std::collections::BTreeMap::new();
    let mut artifact_index = std::collections::BTreeMap::new();
    for summary in &campaign.batches {
        let batch = load_batch(state_dir, &summary.batch_id)
            .unwrap()
            .expect("synthetic batch checkpoint");
        rows += batch.tasks.len();
        for task in &batch.tasks {
            if let Some(hash) = &task.procedural_normalized_content_sha256 {
                content_index.insert(hash.clone(), task.scenario_id.clone());
            }
        }
        for artifact in &batch.imported_artifacts {
            artifact_index.insert(artifact.artifact_sha256.clone(), batch.batch_id.clone());
        }
    }
    (start.elapsed().as_micros(), rows)
}

fn latest_checkpoint_file(dir: &Path) -> PathBuf {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("checkpoint-") && name.ends_with(".json"))
        })
        .max()
        .unwrap()
}

fn campaign_load_measurement(state_dir: &Path) -> (u128, u64) {
    let path = latest_checkpoint_file(&state_dir.join("campaign"));
    let bytes = fs::read(&path).unwrap();
    let len = bytes.len() as u64;
    let start = Instant::now();
    let _: CampaignState = serde_json::from_slice(&bytes).unwrap();
    (start.elapsed().as_micros(), len)
}

fn batch_metadata_scan_measurement(state_dir: &Path, campaign: &CampaignState) -> u128 {
    let start = Instant::now();
    for summary in &campaign.batches {
        let dir = state_dir.join("batches").join(&summary.batch_id);
        if dir.exists() {
            let _ = latest_checkpoint_file(&dir);
        }
    }
    start.elapsed().as_micros()
}

fn print_measurement(
    target: usize,
    state_dir: &Path,
    campaign: &CampaignState,
    optimized_us: u128,
) {
    let bytes = checkpoint_bytes(state_dir);
    let (full_scan_us, rows) = full_scan_resume_lower_bound(state_dir, campaign);
    let (campaign_load_us, campaign_checkpoint_bytes) = campaign_load_measurement(state_dir);
    let metadata_scan_us = batch_metadata_scan_measurement(state_dir, campaign);
    let estimated_prior_us = campaign_load_us + full_scan_us + metadata_scan_us;
    let batch_count = campaign.batches.len();
    let memory_approx = campaign_memory_approximation(campaign);
    println!(
        "SCALABILITY target={target} batches={batch_count} checkpoint_bytes={bytes} campaign_checkpoint_bytes={campaign_checkpoint_bytes} campaign_load_us={campaign_load_us} batch_metadata_scan_us={metadata_scan_us} batch_scan_rebuild_lower_bound_us={full_scan_us} optimized_resume_us={optimized_us} estimated_prior_resume_lower_bound_us={estimated_prior_us} resumed_rows={rows} campaign_memory_approx_bytes={memory_approx}"
    );
}

fn measure_capacity(target: usize) {
    let temp = tempfile::tempdir().unwrap();
    let batch_size = 1_000;
    let state_dir = temp.path().join("state");
    let (config, hashes) = create_synthetic_state(target, batch_size, temp.path());
    let start = Instant::now();
    let campaign = initialize_or_load(&state_dir, &config, &hashes).unwrap();
    let optimized_us = start.elapsed().as_micros();
    assert_eq!(campaign.telemetry.procedural_written, target);
    assert_eq!(campaign.normalized_content_index.len(), target);
    print_measurement(target, &state_dir, &campaign, optimized_us);
}

#[test]
fn synthetic_checkpoint_resume_scales_without_reparsing_committed_batches() {
    for target in [1_000, 10_000, 100_000] {
        measure_capacity(target);
    }
}

#[test]
fn newer_batch_checkpoint_is_reconciled_incrementally_after_interrupted_commit() {
    let temp = tempfile::tempdir().unwrap();
    let state_dir = temp.path().join("state");
    let (config, hashes) = create_synthetic_state(1_000, 1_000, temp.path());
    let batch_id = "batch-000001";
    let mut batch = load_batch(&state_dir, batch_id).unwrap().unwrap();
    batch.tasks[0].rejection_reason = Some("synthetic crash-window change".to_string());
    save_batch(&state_dir, &mut batch).unwrap();

    let resumed = initialize_or_load(&state_dir, &config, &hashes).unwrap();
    let summary = resumed
        .batches
        .iter()
        .find(|summary| summary.batch_id == batch_id)
        .unwrap();
    assert_eq!(summary.checkpoint_generation, batch.generation);
}
