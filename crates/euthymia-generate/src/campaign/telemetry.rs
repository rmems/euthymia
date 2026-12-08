use anyhow::{Result, bail};

use crate::sha256_hex;

use super::state::{BatchState, BatchSummary, CampaignState, LaneStatus};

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
        summary.checkpoint_generation = batch.generation;
    }
    recompute_telemetry(campaign);
}

pub(crate) fn recompute_telemetry(campaign: &mut CampaignState) {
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

pub(crate) fn reset_summary(summary: &mut BatchSummary) {
    summary.status = "planned".to_string();
    summary.attempted = 0;
    summary.procedural_written = 0;
    summary.exported = 0;
    summary.imported = 0;
    summary.rejected = 0;
    summary.duplicate = 0;
    summary.quarantined = false;
    summary.checkpoint_generation = 0;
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

const REJECTION_REASON_PATTERNS: &[(&str, &[&str])] = &[
    ("conflict_or_duplicate", &["conflict", "duplicate"]),
    ("fallback_or_mixed_model", &["fallback", "mixed-model"]),
    ("hash_or_artifact_integrity", &["sha-256", "sha256", "hash"]),
    ("rights_or_approval", &["rights", "approval"]),
    (
        "provider_or_revision_evidence",
        &["provider evidence", "revision"],
    ),
    ("schema_validation", &["schema", "unknown field"]),
    ("privacy_violation", &["privacy"]),
    (
        "critical_failure",
        &["critical failure", "critical-failure"],
    ),
    ("task_or_thread_binding", &["task", "thread", "manifest"]),
];

pub(crate) fn rejection_reason_key(detail: &str) -> &'static str {
    let detail = detail.to_ascii_lowercase();
    REJECTION_REASON_PATTERNS
        .iter()
        .find(|(_, needles)| needles.iter().any(|needle| detail.contains(needle)))
        .map(|(key, _)| *key)
        .unwrap_or("other_validation_failure")
}
