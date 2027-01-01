use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use euthymia_generate::expanded::{
    EXPANDED_CAMPAIGN_AUTHORIZATION_SCHEMA, EXPANDED_CAMPAIGN_MEASUREMENTS_SCHEMA, EvidenceStatus,
    ExpandedCampaignConfig, GoNoGoDecision, Objective, OwnerAuthorization, build_expanded_plan,
    build_expanded_report, parse_expanded_campaign_config, parse_expanded_measurements,
    parse_owner_authorization,
};
use serde_json::{Value, json};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn example_config_value() -> Value {
    serde_json::from_str(
        &fs::read_to_string(workspace_root().join("config/expanded-campaign.v1.example.json"))
            .expect("example config reads"),
    )
    .expect("example config parses")
}

fn closed_gates_config() -> Value {
    let mut config = example_config_value();
    for gate in config["blocking_gates"].as_array_mut().unwrap() {
        gate["state"] = json!("closed");
    }
    config
}

fn authorization_value() -> Value {
    json!({
        "schema": EXPANDED_CAMPAIGN_AUTHORIZATION_SCHEMA,
        "authorized_by": "rmems",
        "authorized_at": "2026-12-31T18:00:00Z",
        "written_reference": "owner-written expanded campaign authorization, 2026-12-31",
        "authorized_objectives": [
            "single_turn_sft",
            "multi_turn_sft",
            "dpo_preference_pairs",
            "independent_evaluation"
        ],
        "max_batch_size": 50,
        "teacher": {
            "provider": "hyperagent",
            "harness": "hyperagent",
            "channel": "hyperagent",
            "model_identity": "DeepSeek V4.1 Flash",
            "token_bound_per_task": 2000
        },
        "rights_basis": {
            "basis": "owner-operated direct Hyperagent generation under reviewed route terms",
            "terms_reference": "rights/hyperagent-review.md#flash",
            "terms_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "review_reference": "rights/hyperagent-review.md"
        },
        "budget": {
            "currency_unit": "owner_credit",
            "campaign_ceiling_microcredits": 10000000,
            "batch_ceiling_microcredits": 500000
        },
        "execution_window": {
            "start": "2027-01-02T00:00:00Z",
            "end": "2027-01-10T00:00:00Z"
        },
        "artifact_retrieval_procedure": "Owner downloads the original JSONL and manifest from Hyperagent unchanged and imports them locally."
    })
}

fn parse_config(value: &Value) -> ExpandedCampaignConfig {
    parse_expanded_campaign_config(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn config_error(value: &Value) -> String {
    let error = parse_expanded_campaign_config(&serde_json::to_vec(value).unwrap()).unwrap_err();
    format!("{error:#}")
}

fn parse_auth(value: &Value) -> OwnerAuthorization {
    parse_owner_authorization(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn auth_error(value: &Value) -> String {
    let error = parse_owner_authorization(&serde_json::to_vec(value).unwrap()).unwrap_err();
    format!("{error:#}")
}

#[allow(clippy::too_many_arguments)]
fn lane_value(
    objective: &str,
    planned: usize,
    exported: usize,
    imported: usize,
    schema_valid: usize,
    rejected: usize,
    admitted: Option<usize>,
    observed: Option<u64>,
    reserves: u64,
    justified: Option<bool>,
) -> Value {
    json!({
        "objective": objective,
        "planned": planned,
        "exported": exported,
        "imported": imported,
        "schema_valid": schema_valid,
        "rejected": rejected,
        "quarantined": 0,
        "duplicates": 0,
        "admitted": admitted,
        "usage": {
            "observed_microcredits": observed,
            "unknown_usage_events": 0,
            "reserves_microcredits": reserves,
            "unreconciled_unknown_usage": false
        },
        "taxonomy_deficits": {},
        "semantic_diversity": {
            "metric": "unique_scenario_clusters",
            "value": "91",
            "evidence_reference": "owner calibration report"
        },
        "lineage_conflicts": 0,
        "failure_modes": [],
        "gaps": [],
        "mature_target_justified": justified
    })
}

fn valid_measurements_value() -> Value {
    json!({
        "schema": EXPANDED_CAMPAIGN_MEASUREMENTS_SCHEMA,
        "currency_unit": "owner_credit",
        "measured_at": "2027-01-05T12:00:00Z",
        "calibration": {
            "objective": "single_turn_sft",
            "slice_candidates": 250,
            "exported": 250,
            "imported": 248,
            "schema_valid": 245,
            "rejected": 3,
            "quarantined": 0,
            "duplicates": 0,
            "admitted": 200,
            "usage": {
                "observed_microcredits": 125000,
                "unknown_usage_events": 0,
                "reserves_microcredits": 250000,
                "unreconciled_unknown_usage": false
            },
            "taxonomy_deficits": {},
            "semantic_diversity": {
                "metric": "unique_scenario_clusters",
                "value": "91",
                "evidence_reference": "owner calibration report"
            },
            "lineage_conflicts": 0,
            "failure_modes": [],
            "gaps": [],
            "measured": true,
            "measured_at": "2027-01-04T12:00:00Z"
        },
        "lanes": [
            lane_value("single_turn_sft", 5000, 1000, 990, 985, 5, Some(820), Some(500000), 2500000, Some(true)),
            lane_value("multi_turn_sft", 2500, 500, 495, 490, 5, Some(400), Some(250000), 1250000, Some(true)),
            lane_value("dpo_preference_pairs", 2500, 500, 498, 495, 3, Some(410), Some(260000), 1250000, Some(true)),
            lane_value("independent_evaluation", 500, 100, 100, 100, 0, Some(95), Some(50000), 250000, Some(true))
        ]
    })
}

#[test]
fn expanded_plan_covers_all_objectives_and_stays_planning_only() {
    let config = parse_config(&closed_gates_config());
    let authorization = parse_auth(&authorization_value());
    let plan = build_expanded_plan(&config, Some(&authorization)).unwrap();
    let repeat = build_expanded_plan(&config, Some(&authorization)).unwrap();
    assert_eq!(
        serde_json::to_vec(&plan).unwrap(),
        serde_json::to_vec(&repeat).unwrap(),
        "plan bytes must be deterministic across runs"
    );
    assert_eq!(plan.total_initial_expansion_target, 10_500);
    assert_eq!(plan.total_mature_corpus_target, 67_000);
    assert_eq!(
        plan.lanes
            .iter()
            .map(|lane| lane.objective)
            .collect::<Vec<_>>(),
        Objective::ALL.to_vec()
    );
    let single = &plan.lanes[0];
    assert_eq!(single.initial_batch_count, 100);
    assert_eq!(single.mature_batch_count, 600);
    assert_eq!(single.calibration_batch_count, 5);
    assert_eq!(single.scaled_initial_batch_count, 95);
    assert_eq!(single.first_batch_id, "single-turn-sft-batch-000001");
    assert_eq!(single.last_initial_batch_id, "single-turn-sft-batch-000100");
    let multi = &plan.lanes[1];
    assert_eq!(multi.initial_batch_count, 50);
    assert_eq!(multi.mature_batch_count, 400);
    assert_eq!(multi.calibration_batch_count, 0);
    let dpo = &plan.lanes[2];
    assert_eq!(dpo.initial_batch_count, 50);
    assert_eq!(dpo.mature_batch_count, 300);
    let eval = &plan.lanes[3];
    assert_eq!(eval.initial_batch_count, 20);
    assert_eq!(eval.mature_batch_count, 80);
    assert_eq!(plan.calibration.objective, Objective::SingleTurnSft);
    assert_eq!(plan.calibration.slice_candidates, 250);
    assert_eq!(plan.calibration.slice_batch_count, 5);
    assert_eq!(
        plan.calibration.first_batch_id,
        "single-turn-sft-batch-000001"
    );
    assert_eq!(
        plan.calibration.last_batch_id,
        "single-turn-sft-batch-000005"
    );
    assert!(plan.planning_only);
    assert!(!plan.live_generation_authorized);
    assert!(plan.open_gates.is_empty());
    assert!(plan.readiness.preparation_complete);
    assert!(plan.readiness.authorized_for_calibration_slice);
    assert!(!plan.readiness.authorized_for_scaled_batches);
    assert_eq!(
        plan.readiness.scaled_batch_gate_reason.as_deref(),
        Some("calibration_slice_not_measured")
    );
    assert_eq!(plan.telemetry_requirements.len(), 14);
    assert!(
        plan.telemetry_requirements
            .iter()
            .any(|item| item == "lineage_conflicts")
    );
    assert_eq!(plan.downstream_gates.len(), 6);
    assert_eq!(plan.out_of_scope.len(), 7);
    assert_eq!(plan.pause_conditions.len(), 8);
    assert_eq!(plan.config_sha256.len(), 64);
    assert!(plan.authorization_sha256.is_some());
    assert_eq!(plan.generated_at, "2026-12-31");
    let summary = plan.authorization.as_ref().unwrap();
    assert_eq!(summary.max_batch_size, 50);
    assert_eq!(summary.teacher.model_identity, "DeepSeek V4.1 Flash");
}

#[test]
fn expanded_plan_blocks_on_open_gates_and_missing_or_mismatched_authorization() {
    let config = parse_config(&example_config_value());
    let plan = build_expanded_plan(&config, None).unwrap();
    assert!(plan.open_gates.contains(&"RM-2707".to_string()));
    assert!(plan.open_gates.contains(&"RM-2710".to_string()));
    assert!(plan.open_gates.contains(&"RM-2711".to_string()));
    assert!(plan.open_gates.contains(&"RM-2712".to_string()));
    assert!(!plan.open_gates.contains(&"RM-2709".to_string()));
    assert!(!plan.readiness.preparation_complete);
    assert!(
        plan.readiness
            .blocking_reasons
            .iter()
            .any(|reason| reason == "blocking_gate_open:RM-2707")
    );
    assert!(
        plan.readiness
            .blocking_reasons
            .iter()
            .any(|reason| reason == "owner_authorization_missing")
    );
    assert!(!plan.readiness.authorized_for_calibration_slice);
    assert_eq!(
        plan.readiness.scaled_batch_gate_reason.as_deref(),
        Some("preparation_incomplete")
    );

    let closed = parse_config(&closed_gates_config());
    let mut auth_value = authorization_value();
    auth_value["max_batch_size"] = json!(25);
    let auth = parse_auth(&auth_value);
    let plan = build_expanded_plan(&closed, Some(&auth)).unwrap();
    assert!(!plan.readiness.preparation_complete);
    for objective in ["single_turn_sft", "multi_turn_sft", "dpo_preference_pairs"] {
        assert!(
            plan.readiness
                .blocking_reasons
                .iter()
                .any(|reason| reason == &format!("batch_size_exceeds_authorization:{objective}")),
            "expected authorization batch-size reason for {objective}"
        );
    }
    assert!(
        !plan
            .readiness
            .blocking_reasons
            .iter()
            .any(|reason| reason == "batch_size_exceeds_authorization:independent_evaluation")
    );

    let mut auth_value = authorization_value();
    auth_value["authorized_objectives"] =
        json!(["single_turn_sft", "multi_turn_sft", "dpo_preference_pairs"]);
    let auth = parse_auth(&auth_value);
    let plan = build_expanded_plan(&closed, Some(&auth)).unwrap();
    assert!(
        plan.readiness
            .blocking_reasons
            .iter()
            .any(|reason| reason == "objective_not_authorized:independent_evaluation")
    );

    let mut waived = example_config_value();
    for gate in waived["blocking_gates"].as_array_mut().unwrap() {
        if gate["issue"] == "RM-2707" {
            gate["state"] = json!("waived");
            gate["waiver"] = json!({
                "rationale": "Owner waived the taxonomy epic for the bounded calibration slice only.",
                "approved_by": "rmems",
                "approved_at": "2026-12-30"
            });
        } else {
            gate["state"] = json!("closed");
        }
    }
    let config = parse_config(&waived);
    let auth = parse_auth(&authorization_value());
    let plan = build_expanded_plan(&config, Some(&auth)).unwrap();
    assert!(plan.open_gates.is_empty());
    assert!(plan.readiness.preparation_complete);
    let gate = plan
        .blocking_gates
        .iter()
        .find(|gate| gate.issue == "RM-2707")
        .unwrap();
    assert!(gate.resolved);
    assert!(gate.waiver.is_some());
}

#[test]
fn invalid_expanded_configs_fail_closed() {
    let mut missing = example_config_value();
    missing["objectives"].as_array_mut().unwrap().pop();
    assert!(config_error(&missing).contains("missing dataset objective"));

    let mut duplicate = example_config_value();
    let first = duplicate["objectives"][0].clone();
    duplicate["objectives"].as_array_mut().unwrap().push(first);
    assert!(config_error(&duplicate).contains("duplicate dataset objective"));

    let mut mature_below = example_config_value();
    mature_below["objectives"][0]["mature_corpus_target"] = json!(100);
    assert!(config_error(&mature_below).contains("mature_corpus_target"));

    let mut zero_batch = example_config_value();
    zero_batch["objectives"][0]["batch_size"] = json!(0);
    assert!(config_error(&zero_batch).contains("batch_size"));

    let mut slice_not_multiple = example_config_value();
    slice_not_multiple["calibration"]["slice_candidates"] = json!(251);
    assert!(config_error(&slice_not_multiple).contains("exact multiple"));

    let mut slice_too_large = example_config_value();
    slice_too_large["calibration"]["slice_candidates"] = json!(6000);
    assert!(config_error(&slice_too_large).contains("initial target"));

    let mut no_calibration_gate = example_config_value();
    no_calibration_gate["calibration"]["require_measurement_before_scaled_batches"] = json!(false);
    assert!(config_error(&no_calibration_gate).contains("calibration must be measured"));

    let mut unknown_field = example_config_value();
    unknown_field["unexpected"] = json!(true);
    assert!(config_error(&unknown_field).contains("unknown field"));

    let mut wrong_schema = example_config_value();
    wrong_schema["schema"] = json!("euthymia-expanded-campaign-config-v0");
    assert!(config_error(&wrong_schema).contains("unknown expanded campaign config schema"));

    let mut bad_date = example_config_value();
    bad_date["generated_at"] = json!("2026-02-30");
    assert!(config_error(&bad_date).contains("generated_at"));

    let mut open_with_waiver = example_config_value();
    open_with_waiver["blocking_gates"][0]["waiver"] = json!({
        "rationale": "not applicable",
        "approved_by": "rmems",
        "approved_at": "2026-12-30"
    });
    assert!(config_error(&open_with_waiver).contains("must not carry a waiver"));

    let mut waived_without_waiver = example_config_value();
    waived_without_waiver["blocking_gates"][0]["state"] = json!("waived");
    assert!(config_error(&waived_without_waiver).contains("requires a recorded waiver"));

    let mut waived_blank = example_config_value();
    waived_blank["blocking_gates"][0]["state"] = json!("waived");
    waived_blank["blocking_gates"][0]["waiver"] = json!({
        "rationale": " ",
        "approved_by": "rmems",
        "approved_at": "2026-12-30"
    });
    assert!(config_error(&waived_blank).contains("waiver.rationale"));

    let mut duplicate_gate = example_config_value();
    let first_gate = duplicate_gate["blocking_gates"][0].clone();
    duplicate_gate["blocking_gates"]
        .as_array_mut()
        .unwrap()
        .push(first_gate);
    assert!(config_error(&duplicate_gate).contains("duplicate blocking gate"));
}

#[test]
fn invalid_authorizations_fail_closed() {
    let mut wrong_schema = authorization_value();
    wrong_schema["schema"] = json!("euthymia-expanded-campaign-authorization-v0");
    assert!(auth_error(&wrong_schema).contains("unknown expanded campaign authorization schema"));

    for field in [
        "authorized_by",
        "written_reference",
        "artifact_retrieval_procedure",
    ] {
        let mut value = authorization_value();
        value[field] = json!(" ");
        assert!(
            auth_error(&value).contains(field),
            "blank {field} must fail"
        );
    }

    let mut bad_timestamp = authorization_value();
    bad_timestamp["authorized_at"] = json!("2026-12-31");
    assert!(auth_error(&bad_timestamp).contains("authorized_at"));

    let mut reversed_window = authorization_value();
    reversed_window["execution_window"] = json!({
        "start": "2027-01-10T00:00:00Z",
        "end": "2027-01-02T00:00:00Z"
    });
    assert!(auth_error(&reversed_window).contains("execution_window.end"));

    let mut equal_window = authorization_value();
    equal_window["execution_window"] = json!({
        "start": "2027-01-02T00:00:00Z",
        "end": "2027-01-02T00:00:00Z"
    });
    assert!(auth_error(&equal_window).contains("execution_window.end"));

    let mut offset_window = authorization_value();
    offset_window["execution_window"] = json!({
        "start": "2027-01-02T00:00:00+02:00",
        "end": "2027-01-01T21:59:00Z"
    });
    assert!(auth_error(&offset_window).contains("execution_window.end"));

    let mut bad_budget = authorization_value();
    bad_budget["budget"]["batch_ceiling_microcredits"] = json!(20000000);
    assert!(auth_error(&bad_budget).contains("batch_ceiling_microcredits"));

    let mut zero_budget = authorization_value();
    zero_budget["budget"]["campaign_ceiling_microcredits"] = json!(0);
    assert!(auth_error(&zero_budget).contains("campaign_ceiling_microcredits"));

    let mut bad_digest = authorization_value();
    bad_digest["rights_basis"]["terms_sha256"] =
        json!("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
    assert!(auth_error(&bad_digest).contains("terms_sha256"));

    let mut wrong_channel = authorization_value();
    wrong_channel["teacher"]["channel"] = json!("openrouter");
    assert!(auth_error(&wrong_channel).contains("hyperagent"));

    let mut wrong_model = authorization_value();
    wrong_model["teacher"]["model_identity"] = json!("Unknown Model");
    assert!(auth_error(&wrong_model).contains("model_identity"));

    let mut blank_revision = authorization_value();
    blank_revision["teacher"]["model_revision"] = json!(" ");
    assert!(auth_error(&blank_revision).contains("model_revision"));

    let mut zero_batch = authorization_value();
    zero_batch["max_batch_size"] = json!(0);
    assert!(auth_error(&zero_batch).contains("max_batch_size"));

    let mut duplicate_objective = authorization_value();
    duplicate_objective["authorized_objectives"] = json!(["single_turn_sft", "single_turn_sft"]);
    assert!(auth_error(&duplicate_objective).contains("duplicate authorized dataset objective"));

    let mut unknown_field = authorization_value();
    unknown_field["secrets"] = json!("nope");
    assert!(auth_error(&unknown_field).contains("unknown field"));
}

#[test]
fn calibration_measurement_gates_scaled_batches() {
    let config = parse_config(&closed_gates_config());
    let auth = parse_auth(&authorization_value());
    let measurements =
        parse_expanded_measurements(&serde_json::to_vec(&valid_measurements_value()).unwrap())
            .unwrap();
    let report = build_expanded_report(&config, Some(&auth), &measurements).unwrap();
    assert!(report.scaled_batches_authorized);
    assert!(report.scaled_batch_gate_reason.is_none());
    assert!(report.calibration.measured);
    assert!(report.calibration.scaled_batches_unlocked);
    assert_eq!(report.calibration.admission_yield, Some(200.0 / 248.0));

    let mut value = valid_measurements_value();
    value["calibration"]["measured"] = json!(false);
    let measurements = parse_expanded_measurements(&serde_json::to_vec(&value).unwrap()).unwrap();
    let report = build_expanded_report(&config, Some(&auth), &measurements).unwrap();
    assert!(!report.scaled_batches_authorized);
    assert_eq!(
        report.scaled_batch_gate_reason.as_deref(),
        Some("calibration_slice_not_measured")
    );
    assert!(!report.calibration.scaled_batches_unlocked);
    assert!(report.pause.recommended);
    assert!(
        report
            .pause
            .observed_conditions
            .contains(&"calibration_slice_unmeasured".to_string())
    );
    let calibration_evidence = report
        .go_no_go_evidence
        .items
        .iter()
        .find(|item| item.criterion == "calibration_slice_measured")
        .unwrap();
    assert_eq!(calibration_evidence.status, EvidenceStatus::Fail);

    let open_config = parse_config(&example_config_value());
    let mut value = valid_measurements_value();
    value["calibration"]["measured"] = json!(true);
    let measurements = parse_expanded_measurements(&serde_json::to_vec(&value).unwrap()).unwrap();
    let report = build_expanded_report(&open_config, None, &measurements).unwrap();
    assert!(!report.scaled_batches_authorized);
    assert_eq!(
        report.scaled_batch_gate_reason.as_deref(),
        Some("preparation_incomplete")
    );
}

#[test]
fn report_totals_yield_cost_and_go_no_go_evidence_are_exact() {
    let config = parse_config(&closed_gates_config());
    let auth = parse_auth(&authorization_value());
    let mut value = valid_measurements_value();
    value["go_no_go"] = json!({
        "decision": "go",
        "rationale": "Calibration yield and diversity support the initial expansion batches under the written authorization.",
        "decided_by": "rmems",
        "decided_at": "2027-01-05T13:00:00Z"
    });
    let measurements = parse_expanded_measurements(&serde_json::to_vec(&value).unwrap()).unwrap();
    let report = build_expanded_report(&config, Some(&auth), &measurements).unwrap();
    assert_eq!(report.totals.planned, 10_500);
    assert_eq!(report.totals.exported, 2_100);
    assert_eq!(report.totals.imported, 2_083);
    assert_eq!(report.totals.schema_valid, 2_070);
    assert_eq!(report.totals.rejected, 13);
    assert_eq!(report.totals.admitted, Some(1_725));
    assert_eq!(report.totals.remaining_to_initial_target, 8_417);
    let yield_value = report.totals.admission_yield.unwrap();
    assert!((yield_value - 1_725.0 / 2_083.0).abs() < 1e-12);
    assert_eq!(report.budget.reserves_microcredits, 5_250_000);
    assert_eq!(report.budget.known_observed_microcredits, 1_060_000);
    assert!(report.budget.observed_complete);
    assert!(!report.budget.unreconciled_unknown_usage);
    let imported_ratio = report.budget.cost_per_imported_candidate.as_ref().unwrap();
    assert_eq!(imported_ratio.observed_microcredits, 1_060_000);
    let admitted_ratio = report.budget.cost_per_admitted_candidate.as_ref().unwrap();
    assert_eq!(admitted_ratio.observed_microcredits, 1_060_000);
    assert!(!report.pause.recommended);
    assert!(
        report
            .go_no_go_evidence
            .items
            .iter()
            .all(|item| item.status == EvidenceStatus::Pass),
        "complete authorized measurements should satisfy every go/no-go criterion"
    );
    assert_eq!(
        report
            .go_no_go_evidence
            .owner_recorded_decision
            .as_ref()
            .map(|decision| decision.decision),
        Some(GoNoGoDecision::Go)
    );
    assert!(
        report
            .admission_boundary
            .contains("never infers or invents")
    );

    let lane = &report.lanes[0];
    assert_eq!(lane.objective, Objective::SingleTurnSft);
    assert_eq!(lane.admission_yield, Some(820.0 / 990.0));
    assert_eq!(lane.remaining_to_initial_target, 4_010);
    assert_eq!(lane.pending_downstream_admission, Some(170));
}

#[test]
fn report_never_invents_admission_usage_diversity_or_justification() {
    let config = parse_config(&closed_gates_config());
    let auth = parse_auth(&authorization_value());
    let mut value = valid_measurements_value();
    value["lanes"][1]["admitted"] = Value::Null;
    value["lanes"][0]["usage"]["observed_microcredits"] = Value::Null;
    value["lanes"][2]["semantic_diversity"] = Value::Null;
    value["lanes"][3]["mature_target_justified"] = Value::Null;
    let measurements = parse_expanded_measurements(&serde_json::to_vec(&value).unwrap()).unwrap();
    let report = build_expanded_report(&config, Some(&auth), &measurements).unwrap();
    assert_eq!(report.totals.admitted, None);
    assert_eq!(report.totals.admission_yield, None);
    assert!(!report.budget.observed_complete);
    assert_eq!(report.budget.cost_per_imported_candidate, None);
    assert_eq!(report.budget.cost_per_admitted_candidate, None);
    assert_eq!(report.lanes[1].admitted, None);
    assert_eq!(report.lanes[1].admission_yield, None);
    assert_eq!(report.lanes[1].pending_downstream_admission, None);
    assert_eq!(report.lanes[2].semantic_diversity, None);
    let evidence = &report.go_no_go_evidence.items;
    let status = |criterion: &str| {
        evidence
            .iter()
            .find(|item| item.criterion == criterion)
            .unwrap()
            .status
    };
    assert_eq!(status("admission_yield_measured"), EvidenceStatus::Unknown);
    assert_eq!(status("usage_observation_complete"), EvidenceStatus::Fail);
    assert_eq!(
        status("mature_corpus_targets_justified"),
        EvidenceStatus::Unknown
    );
    assert!(report.go_no_go_evidence.owner_recorded_decision.is_none());

    let mut value = valid_measurements_value();
    value["lanes"][0]["usage"]["unreconciled_unknown_usage"] = json!(true);
    value["lanes"][0]["usage"]["unknown_usage_events"] = json!(2);
    let measurements = parse_expanded_measurements(&serde_json::to_vec(&value).unwrap()).unwrap();
    let report = build_expanded_report(&config, Some(&auth), &measurements).unwrap();
    assert!(report.pause.recommended);
    assert!(
        report
            .pause
            .observed_conditions
            .contains(&"unknown_usage_unreconciled".to_string())
    );
    let usage_evidence = report
        .go_no_go_evidence
        .items
        .iter()
        .find(|item| item.criterion == "unknown_usage_reconciled")
        .unwrap();
    assert_eq!(usage_evidence.status, EvidenceStatus::Fail);
}

#[test]
fn measurement_validation_rejects_inconsistent_or_incomplete_reports() {
    let config = parse_config(&closed_gates_config());
    let auth = parse_auth(&authorization_value());
    let validate = |value: &Value| -> String {
        let measurements =
            parse_expanded_measurements(&serde_json::to_vec(value).unwrap()).unwrap();
        let error = measurements.validate(&config, Some(&auth)).unwrap_err();
        format!("{error:#}")
    };

    let mut missing_lane = valid_measurements_value();
    missing_lane["lanes"].as_array_mut().unwrap().pop();
    assert!(validate(&missing_lane).contains("missing dataset objective"));

    let mut duplicate_lane = valid_measurements_value();
    let duplicate = duplicate_lane["lanes"][0].clone();
    duplicate_lane["lanes"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);
    assert!(validate(&duplicate_lane).contains("duplicate measurement lane"));

    let mut planned_mismatch = valid_measurements_value();
    planned_mismatch["lanes"][0]["planned"] = json!(4999);
    assert!(validate(&planned_mismatch).contains("planned"));

    let mut imported_above_exported = valid_measurements_value();
    imported_above_exported["lanes"][0]["imported"] = json!(1001);
    assert!(validate(&imported_above_exported).contains("imported"));

    let mut admitted_above_imported = valid_measurements_value();
    admitted_above_imported["lanes"][0]["admitted"] = json!(991);
    assert!(validate(&admitted_above_imported).contains("admitted"));

    let mut calibration_mismatch = valid_measurements_value();
    calibration_mismatch["calibration"]["slice_candidates"] = json!(200);
    assert!(validate(&calibration_mismatch).contains("slice_candidates"));

    let mut calibration_admitted = valid_measurements_value();
    calibration_admitted["calibration"]["admitted"] = json!(249);
    assert!(validate(&calibration_admitted).contains("calibration.admitted"));

    let mut currency_mismatch = valid_measurements_value();
    currency_mismatch["currency_unit"] = json!("usd");
    assert!(validate(&currency_mismatch).contains("currency unit"));

    let mut unreconciled_without_reference = valid_measurements_value();
    unreconciled_without_reference["lanes"][0]["usage"]["unknown_usage_events"] = json!(1);
    assert!(validate(&unreconciled_without_reference).contains("reconciliation_reference"));

    let mut zero_deficit = valid_measurements_value();
    zero_deficit["lanes"][0]["taxonomy_deficits"] = json!({"breakups/EA": 0});
    assert!(validate(&zero_deficit).contains("positive"));

    let mut blank_failure_mode = valid_measurements_value();
    blank_failure_mode["lanes"][0]["failure_modes"] = json!([""]);
    assert!(validate(&blank_failure_mode).contains("failure_modes"));

    let mut blank_metric = valid_measurements_value();
    blank_metric["calibration"]["semantic_diversity"]["value"] = json!("");
    assert!(validate(&blank_metric).contains("semantic_diversity.value"));

    let mut bad_decision = valid_measurements_value();
    bad_decision["go_no_go"] = json!({
        "decision": "go",
        "rationale": " ",
        "decided_by": "rmems",
        "decided_at": "2027-01-05T13:00:00Z"
    });
    assert!(validate(&bad_decision).contains("go_no_go.rationale"));
}

fn run_generate(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_euthymia-generate"))
        .args(args)
        .output()
        .expect("euthymia-generate runs")
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "command failed:\nstdout {}\nstderr {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn expanded_cli_plan_and_report_are_deterministic_and_refuse_drift() {
    let temp = tempfile::tempdir().unwrap();
    let config_path = temp.path().join("expanded-config.json");
    let authorization_path = temp.path().join("authorization.json");
    let measurements_path = temp.path().join("measurements.json");
    let state_dir = temp.path().join("state");
    fs::write(
        &config_path,
        serde_json::to_vec_pretty(&closed_gates_config()).unwrap(),
    )
    .unwrap();
    fs::write(
        &authorization_path,
        serde_json::to_vec_pretty(&authorization_value()).unwrap(),
    )
    .unwrap();
    fs::write(
        &measurements_path,
        serde_json::to_vec_pretty(&valid_measurements_value()).unwrap(),
    )
    .unwrap();

    let plan_args = vec![
        "expanded-plan".to_string(),
        "--config".to_string(),
        config_path.display().to_string(),
        "--state-dir".to_string(),
        state_dir.display().to_string(),
        "--authorization".to_string(),
        authorization_path.display().to_string(),
    ];
    let first = run_generate(&plan_args);
    assert_success(&first);
    let plan_path = state_dir.join("expanded-plan.json");
    let plan_bytes = fs::read(&plan_path).unwrap();
    let second = run_generate(&plan_args);
    assert_success(&second);
    assert!(String::from_utf8_lossy(&second.stdout).contains("unchanged"));
    assert_eq!(fs::read(&plan_path).unwrap(), plan_bytes);

    let mut drifted = closed_gates_config();
    drifted["objectives"][0]["initial_expansion_target"] = json!(5050);
    let drifted_path = temp.path().join("drifted-config.json");
    fs::write(&drifted_path, serde_json::to_vec_pretty(&drifted).unwrap()).unwrap();
    let drift = run_generate(&[
        "expanded-plan".to_string(),
        "--config".to_string(),
        drifted_path.display().to_string(),
        "--state-dir".to_string(),
        state_dir.display().to_string(),
        "--authorization".to_string(),
        authorization_path.display().to_string(),
    ]);
    assert!(!drift.status.success());
    assert!(String::from_utf8_lossy(&drift.stderr).contains("refusing overwrite"));
    assert_eq!(fs::read(&plan_path).unwrap(), plan_bytes);

    let report_path = state_dir.join("expanded-report.json");
    let report_args = vec![
        "expanded-report".to_string(),
        "--config".to_string(),
        config_path.display().to_string(),
        "--state-dir".to_string(),
        state_dir.display().to_string(),
        "--authorization".to_string(),
        authorization_path.display().to_string(),
        "--measurements".to_string(),
        measurements_path.display().to_string(),
    ];
    let report_run = run_generate(&report_args);
    assert_success(&report_run);
    let report_stdout = String::from_utf8_lossy(&report_run.stdout);
    assert!(report_stdout.contains("scaled_batches_authorized=true"));
    let report: Value = serde_json::from_slice(&fs::read(&report_path).unwrap()).unwrap();
    assert_eq!(report["schema"], "euthymia-expanded-campaign-report-v1");
    assert_eq!(report["totals"]["admitted"], 1725);
    assert_eq!(report["scaled_batches_authorized"], true);

    let repeat = run_generate(&report_args);
    assert_success(&repeat);
    assert!(String::from_utf8_lossy(&repeat.stdout).contains("unchanged"));

    let mut changed = valid_measurements_value();
    changed["lanes"][0]["admitted"] = json!(800);
    let changed_path = temp.path().join("changed-measurements.json");
    fs::write(&changed_path, serde_json::to_vec_pretty(&changed).unwrap()).unwrap();
    let drift = run_generate(&[
        "expanded-report".to_string(),
        "--config".to_string(),
        config_path.display().to_string(),
        "--state-dir".to_string(),
        state_dir.display().to_string(),
        "--authorization".to_string(),
        authorization_path.display().to_string(),
        "--measurements".to_string(),
        changed_path.display().to_string(),
    ]);
    assert!(!drift.status.success());
    assert!(String::from_utf8_lossy(&drift.stderr).contains("refusing overwrite"));
}

#[test]
fn expanded_cli_example_config_fails_closed_before_authorization() {
    let temp = tempfile::tempdir().unwrap();
    let state_dir = temp.path().join("state");
    let output = run_generate(&[
        "expanded-plan".to_string(),
        "--config".to_string(),
        workspace_root()
            .join("config/expanded-campaign.v1.example.json")
            .display()
            .to_string(),
        "--state-dir".to_string(),
        state_dir.display().to_string(),
    ]);
    assert_success(&output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("owner_authorization_missing"));
    assert!(stderr.contains("blocking_gate_open:RM-2710"));
    let plan: Value =
        serde_json::from_slice(&fs::read(state_dir.join("expanded-plan.json")).unwrap()).unwrap();
    assert_eq!(plan["readiness"]["preparation_complete"], false);
    assert_eq!(plan["readiness"]["authorized_for_scaled_batches"], false);
    assert_eq!(plan["live_generation_authorized"], false);
    assert_eq!(plan["planning_only"], true);
}
