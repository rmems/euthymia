use std::fs;
use std::path::PathBuf;

use euthymia_generate::campaign::{
    InputHashes, UsageMetadata, initialize_or_load, reconcile_usage, record_usage,
    reserve_export_budget,
};
use euthymia_generate::plan::build_plan;
use euthymia_generate::taxonomy::load_taxonomy;
use euthymia_generate::{GENERATION_CONFIG_SCHEMA, GenerationConfig};

fn workspace_root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn config(target: usize, batch_size: usize) -> GenerationConfig {
    let mut config = GenerationConfig::default();
    config.campaign.target_candidates = target;
    config.campaign.batch_size = batch_size;
    config
}

#[test]
fn capacity_scenarios_plan_bounded_batches_without_materializing_a_corpus() {
    let root = workspace_root();
    for target in [250, 1_000, 5_000, 20_000, 50_000, 100_000] {
        let cfg = config(target, 100);
        cfg.validate().unwrap();
        let taxonomy = load_taxonomy(&cfg, &root).unwrap();
        let plan = build_plan(&taxonomy, target, 100, cfg.seed).unwrap();
        assert_eq!(plan.report.target_candidates, target);
        assert_eq!(plan.report.batch_count, target.div_ceil(100));
        assert!(plan.report.batch_size <= 100);
        assert_eq!(
            plan.report
                .families
                .iter()
                .flat_map(|family| family.cells.iter().map(|cell| cell.planned_candidates))
                .sum::<usize>(),
            target
        );
        assert!(
            plan.report
                .families
                .iter()
                .flat_map(|family| family.cells.iter())
                .all(|cell| cell.planned_candidates > 0),
            "every nonzero taxonomy cell remains represented"
        );
        if target == 250 {
            assert!(
                plan.report
                    .families
                    .iter()
                    .flat_map(|family| family.cells.iter())
                    .all(|cell| cell.planned_candidates == cell.base_quota)
            );
        }
        let slots_a = plan.slots(0, 10).unwrap();
        let slots_b = plan.slots(0, 10).unwrap();
        assert_eq!(
            slots_a
                .iter()
                .map(|slot| slot.scenario_id())
                .collect::<Vec<_>>(),
            slots_b
                .iter()
                .map(|slot| slot.scenario_id())
                .collect::<Vec<_>>(),
            "slot identifiers are stable across replanning"
        );
    }
}

#[test]
fn invalid_or_contradictory_configs_fail_closed() {
    for (target, batch_size) in [(26, 10), (250, 0), (250, 251), (1_000_001, 10)] {
        let cfg = config(target, batch_size);
        assert!(
            cfg.validate().is_err(),
            "target {target} batch {batch_size} must fail"
        );
    }
    let unknown = GenerationConfig {
        schema: "other".to_string(),
        ..GenerationConfig::default()
    };
    assert!(unknown.validate().is_err());
    assert_eq!(GENERATION_CONFIG_SCHEMA, "euthymia-generation-config-v1");

    let mut zero_tokens = config(250, 25);
    zero_tokens.teacher.token_bound_per_task = Some(0);
    assert!(zero_tokens.validate().is_err());
    let mut escaping = config(250, 25);
    escaping.taxonomy.coverage_path = "../outside.csv".to_string();
    assert!(escaping.validate().is_err());
    let mut overflowing = config(250, 1_000);
    overflowing.campaign.target_candidates = 1_000;
    overflowing.budget.reserve_per_task_microcredits = Some(u64::MAX);
    assert!(overflowing.validate().is_err());
}

fn hashes(_config: &GenerationConfig) -> InputHashes {
    InputHashes {
        config_sha256: "a".repeat(64),
        template_sha256: "b".repeat(64),
        taxonomy_sha256: "c".repeat(64),
        contract_sha256: "d".repeat(64),
    }
}

fn usage<'a>(
    batch_id: &'a str,
    currency_unit: &'a str,
    source: &'a str,
    timestamp: &'a str,
) -> UsageMetadata<'a> {
    UsageMetadata {
        batch_id,
        currency_unit,
        source,
        timestamp,
    }
}

fn budget_config() -> GenerationConfig {
    let mut cfg = config(250, 25);
    cfg.budget.currency_unit = "hyperagent_credit".to_string();
    cfg.budget.estimated_cost_per_task_microcredits = Some(125);
    cfg.budget.reserve_per_task_microcredits = None;
    cfg.budget.campaign_ceiling_microcredits = Some(500);
    cfg.budget.batch_ceiling_microcredits = Some(500);
    cfg
}

fn assert_invalid_usage_rejected(campaign: &mut euthymia_generate::campaign::CampaignState) {
    assert!(
        record_usage(
            campaign,
            usage(
                "batch-000001",
                "other_unit",
                "operator evidence",
                "2026-12-07T00:00:00Z",
            ),
            Some(100),
        )
        .is_err(),
        "mismatched units fail"
    );
    assert!(
        record_usage(
            campaign,
            usage(
                "batch-999999",
                "hyperagent_credit",
                "operator evidence",
                "2026-12-07T00:00:00Z",
            ),
            Some(100),
        )
        .is_err(),
        "unknown batches fail"
    );
    assert!(
        record_usage(
            campaign,
            usage(
                "batch-000001",
                "hyperagent_credit",
                "operator evidence",
                "2026-12-07T00:00:00",
            ),
            Some(100),
        )
        .is_err(),
        "timezone-less timestamps fail"
    );
}

fn assert_unknown_usage_blocks(
    campaign: &mut euthymia_generate::campaign::CampaignState,
    cfg: &GenerationConfig,
) {
    record_usage(
        campaign,
        usage(
            "batch-000001",
            "hyperagent_credit",
            "operator observed missing usage evidence",
            "2026-12-07T00:00:00Z",
        ),
        None,
    )
    .unwrap();
    assert!(
        campaign
            .ledger
            .iter()
            .any(|entry| entry.kind == "usage_unknown" && entry.amount_microcredits.is_none()),
        "unknown usage remains unknown rather than zero"
    );
    assert!(
        reserve_export_budget(campaign, cfg, "batch-000002", 1).is_err(),
        "unknown usage blocks further issuance"
    );
}

#[test]
fn budget_ledger_is_exact_blocks_unknown_usage_and_never_invents_zero() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = budget_config();
    let mut campaign = initialize_or_load(temp.path(), &cfg, &hashes(&cfg)).unwrap();

    let reserved = reserve_export_budget(&mut campaign, &cfg, "batch-000001", 4).unwrap();
    assert_eq!(reserved, 500);
    assert_eq!(campaign.ledger.len(), 1);
    assert!(
        reserve_export_budget(&mut campaign, &cfg, "batch-000002", 1).is_err(),
        "campaign ceiling stops further issuance"
    );
    assert_invalid_usage_rejected(&mut campaign);
    assert_unknown_usage_blocks(&mut campaign, &cfg);
    reconcile_usage(
        &mut campaign,
        usage(
            "batch-000001",
            "hyperagent_credit",
            "operator reconciliation",
            "2026-12-07T01:00:00Z",
        ),
    )
    .unwrap();
    assert!(
        reserve_export_budget(&mut campaign, &cfg, "batch-000002", 1).is_err(),
        "ceiling still blocks even after reconciliation"
    );
    assert!(fs::read_dir(temp.path()).unwrap().next().is_none());
}

#[test]
fn observed_usage_replaces_prior_reserve_without_double_counting() {
    let replacement_temp = tempfile::tempdir().unwrap();
    let cfg = budget_config();
    let mut replacement = initialize_or_load(replacement_temp.path(), &cfg, &hashes(&cfg)).unwrap();
    reserve_export_budget(&mut replacement, &cfg, "batch-000001", 2).unwrap();
    record_usage(
        &mut replacement,
        usage(
            "batch-000001",
            "hyperagent_credit",
            "operator provider receipt",
            "2026-12-07T02:00:00Z",
        ),
        Some(100),
    )
    .unwrap();
    assert_eq!(
        reserve_export_budget(&mut replacement, &cfg, "batch-000002", 2).unwrap(),
        250,
        "observed batch usage replaces rather than double-counts its prior reserve"
    );
}

#[test]
fn checked_config_examples_validate_offline() {
    let root = workspace_root();
    for path in [
        "config/sft-generation.v1.json",
        "config/sft-generation.capacity-1000.example.json",
        "config/sft-generation.capacity-100000.example.json",
    ] {
        let bytes = fs::read(root.join(path)).unwrap();
        let config: GenerationConfig = serde_json::from_slice(&bytes).unwrap();
        config.validate().unwrap();
        assert!(config.teacher.model_revision.is_none());
    }
}
