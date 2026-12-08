use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use crate::GenerationConfig;
use crate::plan::CampaignPlan;

use super::budget::{campaign_liability_microcredits, unreconciled_unknown_usage};
use super::state::{BatchState, CampaignState, LaneStatus, TaskState};
use super::store::load_batch;
use super::telemetry::rejection_reason_key;

#[derive(Default)]
struct BatchQualityFacts {
    procedural_completed: BTreeMap<String, usize>,
    teacher_imported: BTreeMap<String, usize>,
    covered_cells: BTreeMap<String, BTreeSet<String>>,
    quarantined_batches: usize,
    unresolved_rights_batches: usize,
}

fn increment_count(counts: &mut BTreeMap<String, usize>, key: &str) {
    *counts.entry(key.to_string()).or_insert(0) += 1;
}

fn note_batch_flags(batch: &BatchState, facts: &mut BatchQualityFacts) {
    if batch.quarantined {
        facts.quarantined_batches += 1;
    }
    let has_imports = batch
        .tasks
        .iter()
        .any(|task| task.teacher_status == LaneStatus::Imported);
    if has_imports && !batch.training_or_export_approved {
        facts.unresolved_rights_batches += 1;
    }
}

fn note_task_coverage(task: &TaskState, facts: &mut BatchQualityFacts) {
    if task.procedural_status == LaneStatus::Written {
        increment_count(&mut facts.procedural_completed, &task.taxonomy_cell);
    }
    if task.teacher_status == LaneStatus::Imported {
        increment_count(&mut facts.teacher_imported, &task.taxonomy_cell);
    }
    if task.procedural_status == LaneStatus::Written || task.teacher_status == LaneStatus::Imported
    {
        facts
            .covered_cells
            .entry(task.taxonomy_cell.clone())
            .or_default()
            .insert(task.lineage_id.clone());
    }
}

fn collect_batch_quality_facts(state_dir: &Path, campaign: &CampaignState) -> BatchQualityFacts {
    let mut facts = BatchQualityFacts::default();
    for summary in &campaign.batches {
        let Ok(Some(batch)) = load_batch(state_dir, &summary.batch_id) else {
            continue;
        };
        note_batch_flags(&batch, &mut facts);
        for task in &batch.tasks {
            note_task_coverage(task, &mut facts);
        }
    }
    facts
}

fn quota_maps(
    plan: &CampaignPlan,
    covered_cells: &BTreeMap<String, BTreeSet<String>>,
) -> (BTreeMap<String, usize>, BTreeMap<String, usize>) {
    let mut quota_deficits = BTreeMap::new();
    let mut quota_targets = BTreeMap::new();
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
    (quota_targets, quota_deficits)
}

fn push_pause_condition(condition: bool, label: &'static str, output: &mut Vec<&'static str>) {
    if condition {
        output.push(label);
    }
}

fn pause_conditions(
    config: &GenerationConfig,
    campaign: &CampaignState,
    facts: &BatchQualityFacts,
    unknown_usage_unreconciled: bool,
) -> Vec<&'static str> {
    let mut conditions = Vec::new();
    push_pause_condition(
        config.pause_thresholds.pause_on_unknown_usage && unknown_usage_unreconciled,
        "unknown_usage_unreconciled",
        &mut conditions,
    );
    push_pause_condition(
        config.pause_thresholds.pause_on_missing_provenance && facts.quarantined_batches > 0,
        "missing_or_unresolved_provenance",
        &mut conditions,
    );
    push_pause_condition(
        config.pause_thresholds.pause_on_unresolved_rights && facts.unresolved_rights_batches > 0,
        "training_or_export_rights_unresolved",
        &mut conditions,
    );
    push_pause_condition(
        config
            .pause_thresholds
            .max_duplicate_events
            .is_some_and(|threshold| campaign.telemetry.duplicates > threshold),
        "duplicate_threshold_exceeded",
        &mut conditions,
    );
    push_pause_condition(
        config
            .pause_thresholds
            .max_rejected_candidates
            .is_some_and(|threshold| campaign.telemetry.rejected > threshold),
        "rejection_threshold_exceeded",
        &mut conditions,
    );
    push_pause_condition(
        config
            .pause_thresholds
            .max_quarantined_batches
            .is_some_and(|threshold| facts.quarantined_batches > threshold),
        "quarantine_threshold_exceeded",
        &mut conditions,
    );
    conditions
}

#[derive(Default)]
struct LedgerTotals {
    reserved: u128,
    observed: u128,
}

fn ledger_totals(campaign: &CampaignState) -> LedgerTotals {
    let mut totals = LedgerTotals::default();
    for entry in &campaign.ledger {
        let Some(amount) = entry.amount_microcredits else {
            continue;
        };
        match entry.kind.as_str() {
            "reserve" => totals.reserved += u128::from(amount),
            "usage_observed" => totals.observed += u128::from(amount),
            _ => {}
        }
    }
    totals
}

fn audit_rejection_reasons(campaign: &CampaignState) -> BTreeMap<String, usize> {
    let mut rejection_reasons = BTreeMap::new();
    for event in &campaign.audit_events {
        if event.kind == "ingest_rejected" || event.kind == "ingest_conflict_rejected" {
            *rejection_reasons
                .entry(rejection_reason_key(&event.detail).to_string())
                .or_insert(0) += 1;
        }
    }
    rejection_reasons
}

fn telemetry_json(campaign: &CampaignState, quota_deficits: &BTreeMap<String, usize>) -> Value {
    serde_json::json!({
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
    })
}

fn taxonomy_json(
    facts: &BatchQualityFacts,
    quota_targets: &BTreeMap<String, usize>,
    quota_deficits: &BTreeMap<String, usize>,
) -> Value {
    serde_json::json!({
        "targets": quota_targets,
        "procedural_completed": facts.procedural_completed,
        "teacher_imported": facts.teacher_imported,
        "quota_deficits": quota_deficits
    })
}

fn audit_json(campaign: &CampaignState, rejection_reasons: &BTreeMap<String, usize>) -> Value {
    serde_json::json!({
        "events": &campaign.audit_events,
        "ingest_rejected": campaign.audit_events.iter().filter(|event| event.kind == "ingest_rejected").count(),
        "ingest_conflict_rejected": campaign.audit_events.iter().filter(|event| event.kind == "ingest_conflict_rejected").count(),
        "rejection_reasons": rejection_reasons
    })
}

fn observed_cost_ratio(campaign: &CampaignState, observed: u128) -> Value {
    if campaign.telemetry.imported == 0 || observed == 0 {
        return Value::Null;
    }
    serde_json::json!({
        "observed_microcredits": observed,
        "imported_candidates": campaign.telemetry.imported,
        "completeness": "operator-reported observations only; not certified total cost"
    })
}

fn budget_json(config: &GenerationConfig, campaign: &CampaignState, totals: LedgerTotals) -> Value {
    serde_json::json!({
        "currency_unit": &config.budget.currency_unit,
        "reserved_microcredits": totals.reserved,
        "observed_microcredits": totals.observed,
        "liability_microcredits": campaign_liability_microcredits(campaign),
        "unknown_usage_events": campaign.ledger.iter().filter(|entry| entry.kind == "usage_unknown").count(),
        "observed_cost_per_imported_candidate_ratio": observed_cost_ratio(campaign, totals.observed),
        "cost_per_admitted_microcredits": null,
        "remote_spend_cap_note": "manual HyperAgent website execution cannot enforce provider-side spend; local controls limit task-pack issuance only",
        "ledger": &campaign.ledger
    })
}

fn novelty_json() -> Value {
    serde_json::json!({
        "exact_duplicate_handling": "normalized exact user/response content hashes are indexed across checkpoints; conflicting identities fail closed",
        "near_duplicate_handoff": {
            "schema": "euthymia-dedup-handoff-v1",
            "target_issue": "#20",
            "note": "bounded near-duplicate detection is the downstream dedup/split lane; this campaign report does not invent similarity verdicts"
        }
    })
}

pub fn quality_report(
    state_dir: &Path,
    campaign: &CampaignState,
    plan: &CampaignPlan,
    config: &GenerationConfig,
) -> Value {
    let facts = collect_batch_quality_facts(state_dir, campaign);
    let (quota_targets, quota_deficits) = quota_maps(plan, &facts.covered_cells);
    let unknown_usage_unreconciled = unreconciled_unknown_usage(campaign);
    let pause_conditions = pause_conditions(config, campaign, &facts, unknown_usage_unreconciled);
    let pause_recommended = !pause_conditions.is_empty();
    let totals = ledger_totals(campaign);
    let rejection_reasons = audit_rejection_reasons(campaign);
    serde_json::json!({
        "schema": "euthymia-campaign-quality-report-v1",
        "campaign_id": campaign.campaign_id,
        "telemetry": telemetry_json(campaign, &quota_deficits),
        "batches": &campaign.batches,
        "taxonomy": taxonomy_json(&facts, &quota_targets, &quota_deficits),
        "audit": audit_json(campaign, &rejection_reasons),
        "pause": {
            "configured_thresholds": &config.pause_thresholds,
            "recommended": pause_recommended,
            "conditions": pause_conditions
        },
        "novelty": novelty_json(),
        "budget": budget_json(config, campaign, totals),
        "admission_note": "candidate validation is distinct from independent behavioral admission; admitted counts are never invented"
    })
}
