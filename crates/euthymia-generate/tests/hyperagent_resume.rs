pub mod hyperagent_support;

use std::fs;
use std::path::Path;

use hyperagent_support::*;
use serde_json::Value;

fn checkpoint_artifact_hashes(fixture: &ExportFixture) -> Vec<String> {
    let checkpoint = latest_checkpoint(&fixture.state.join("batches").join("batch-000001"));
    let batch_state: Value = serde_json::from_slice(&fs::read(checkpoint).unwrap()).unwrap();
    batch_state["imported_artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|artifact| artifact["artifact_sha256"].as_str().unwrap().to_string())
        .collect()
}

fn assert_conflicting_reimport_rejected(fixture: &ExportFixture, temp: &Path) {
    let (records, manifest, hash) = make_artifact(
        artifact_spec(temp, "conflicting.jsonl", &fixture.pack, &[0]),
        |envelopes| {
            envelopes[0]["record"]["response"] = format!(
                "{} Take one slow breath first.",
                envelopes[0]["record"]["response"].as_str().unwrap()
            )
            .into();
        },
    );
    let evidence = evidence_for_artifact(fixture, temp, "conflicting.jsonl", &hash);
    let conflict = run_generate(&ingest_args(fixture, &records, &manifest, Some(&evidence)));
    assert!(!conflict.status.success());
    assert!(
        String::from_utf8_lossy(&conflict.stderr).contains("conflicting re-import"),
        "stderr: {}",
        String::from_utf8_lossy(&conflict.stderr)
    );
}

#[test]
fn partial_imports_resume_incrementally_without_duplicate_tasks() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let first = import_artifact(&fixture, temp.path(), "first.jsonl", &[0]);
    let second = import_artifact(&fixture, temp.path(), "second.jsonl", &[1, 2]);
    let report = report_json(&fixture.config, &fixture.state);
    assert_eq!(
        report["telemetry"]["imported"], 3,
        "telemetry reports cumulative imports: {report}"
    );
    assert_eq!(
        checkpoint_artifact_hashes(&fixture),
        vec![first.artifact_sha256, second.artifact_sha256]
    );

    let exact_reimport = run_generate(&ingest_args(
        &fixture,
        &first.records,
        &first.manifest,
        Some(&first.evidence),
    ));
    assert_success(&exact_reimport);
    assert!(String::from_utf8_lossy(&exact_reimport.stdout).contains("idempotent re-import"));
    assert_conflicting_reimport_rejected(&fixture, temp.path());
}

fn recovery_cli<'a>(
    config: &'a Path,
    state: &'a Path,
    raw: &'a Path,
    rights: &'a Path,
) -> ExportCli<'a> {
    ExportCli {
        config,
        state,
        raw,
        rights,
    }
}

#[test]
fn completed_uncommitted_export_output_is_adopted_without_duplicate_reserve() {
    let temp = tempfile::tempdir().unwrap();
    let source = setup_export(temp.path());
    let recovery_state = temp.path().join("recovery-state");
    let recovery_raw = temp.path().join("recovery-raw");
    fs::create_dir(&recovery_raw).unwrap();
    assert_success(&run_generate(&plan_args(&source.config, &recovery_state)));
    copy_dir_recursive(
        &source.raw.join("batch-000001-export"),
        &recovery_raw.join("batch-000001-export"),
    );
    assert_success(&run_generate(&export_args(
        recovery_cli(
            &source.config,
            &recovery_state,
            &recovery_raw,
            &source.rights,
        ),
        "batch-000001",
    )));
    let report = report_json(&source.config, &recovery_state);
    assert_eq!(report["telemetry"]["exported"], 3);
    let reserve_entries = report["budget"]["ledger"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["kind"] == "reserve")
        .count();
    assert_eq!(
        reserve_entries, 1,
        "recovery must not duplicate reserve accounting"
    );
}

fn prepare_issued_recovery(
    source: &ExportFixture,
    temp: &Path,
) -> (ExportFixture, std::path::PathBuf) {
    let state = temp.join("import-recovery-state");
    let raw = temp.join("import-recovery-raw");
    fs::create_dir(&raw).unwrap();
    assert_success(&run_generate(&plan_args(&source.config, &state)));
    assert_success(&run_generate(&export_args(
        recovery_cli(&source.config, &state, &raw, &source.rights),
        "batch-000001",
    )));
    let fixture = ExportFixture {
        config: source.config.clone(),
        rights: source.rights.clone(),
        state: state.clone(),
        raw,
        pack_path: source.pack_path.clone(),
        pack: source.pack.clone(),
    };
    (fixture, state)
}

#[test]
fn completed_uncommitted_import_output_is_adopted_on_resume() {
    let temp = tempfile::tempdir().unwrap();
    let source = setup_export(temp.path());
    let artifact = import_artifact(&source, temp.path(), "resume-import.jsonl", &[0, 1, 2]);
    let (recovery, recovery_state) = prepare_issued_recovery(&source, temp.path());
    let import_name = format!("batch-000001-import-{}", &artifact.artifact_sha256[..12]);
    copy_dir_recursive(
        &source.raw.join(&import_name),
        &recovery.raw.join(&import_name),
    );
    assert_success(&run_generate(&ingest_args(
        &recovery,
        &artifact.records,
        &artifact.manifest,
        Some(&artifact.evidence),
    )));
    let report = report_json(&source.config, &recovery_state);
    assert_eq!(report["telemetry"]["imported"], 3);
}

fn assert_independent_lane_hash_state(fixture: &ExportFixture) {
    let campaign_checkpoint = latest_checkpoint(&fixture.state.join("campaign"));
    let campaign_state: Value =
        serde_json::from_slice(&fs::read(campaign_checkpoint).unwrap()).unwrap();
    assert_eq!(
        campaign_state["normalized_content_index"]
            .as_object()
            .unwrap()
            .len(),
        6,
        "reconciliation must retain independent procedural and teacher content hashes"
    );
    let batch_checkpoint = latest_checkpoint(&fixture.state.join("batches/batch-000001"));
    let batch_state: Value = serde_json::from_slice(&fs::read(batch_checkpoint).unwrap()).unwrap();
    let task = &batch_state["tasks"][0];
    assert!(task["procedural_normalized_content_sha256"].is_string());
    assert!(task["teacher_normalized_content_sha256"].is_string());
}

fn assert_shared_lineage_counted_once(report: &Value) {
    let deficit_sum: u64 = report["taxonomy"]["quota_deficits"]
        .as_object()
        .unwrap()
        .values()
        .map(|value| value.as_u64().unwrap())
        .sum();
    assert_eq!(
        deficit_sum, 247,
        "three shared lineage slots must count once even when both lanes produced candidates: {report}"
    );
    assert_eq!(report["telemetry"]["procedural_written"], 3);
    assert_eq!(report["telemetry"]["imported"], 3);
}

#[test]
fn procedural_and_teacher_alternates_count_once_for_quota_coverage() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    assert_success(&run_generate(&procedural_args(
        &fixture.config,
        &fixture.state,
        &fixture.raw,
        "batch-000001",
    )));
    import_artifact(&fixture, temp.path(), "quota-alternates.jsonl", &[0, 1, 2]);
    let report = report_json(&fixture.config, &fixture.state);
    assert_shared_lineage_counted_once(&report);
    assert_independent_lane_hash_state(&fixture);
}

#[test]
fn interrupted_export_commit_recovers_reservation_and_enforces_ceiling() {
    let temp = tempfile::tempdir().unwrap();
    let config = write_config(temp.path());
    mutate_json_file(&config, |config_json| {
        config_json["budget"]["reserve_per_task_microcredits"] = 25.into();
        config_json["budget"]["campaign_ceiling_microcredits"] = 75.into();
    });
    let rights = write_rights(temp.path(), "approved", false);
    let state = temp.path().join("crash-state");
    let raw = temp.path().join("crash-raw");
    fs::create_dir(&raw).unwrap();
    assert_success(&run_generate(&plan_args(&config, &state)));
    assert_success(&run_generate(&export_args(
        recovery_cli(&config, &state, &raw, &rights),
        "batch-000001",
    )));

    let committed_campaign = state.join("campaign/checkpoint-000002.json");
    assert!(committed_campaign.exists());
    fs::remove_file(committed_campaign).unwrap();

    let report = report_json(&config, &state);
    let reserves: Vec<_> = report["budget"]["ledger"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["kind"] == "reserve")
        .collect();
    assert_eq!(reserves.len(), 1, "recovered report: {report}");
    assert_eq!(reserves[0]["amount_microcredits"], 75);
    assert!(
        reserves[0]["note"]
            .as_str()
            .unwrap()
            .contains("recovered issuance reserve")
    );

    let output = run_generate(&export_args(
        recovery_cli(&config, &state, &raw, &rights),
        "batch-000002",
    ));
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("campaign budget ceiling"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!raw.join("batch-000002-export").exists());
}
