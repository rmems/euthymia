pub mod hyperagent_support;

use std::fs;
use std::path::Path;

use hyperagent_support::*;
use serde_json::Value;

fn read_import_run(fixture: &ExportFixture, artifact_sha256: &str) -> Value {
    serde_json::from_str(
        &fs::read_to_string(
            fixture
                .raw
                .join(format!("batch-000001-import-{}", &artifact_sha256[..12]))
                .join("run.json"),
        )
        .unwrap(),
    )
    .unwrap()
}

fn assert_valid_candidates(import_dir: &Path) {
    let candidates: Vec<Value> = fs::read_to_string(import_dir.join("candidates.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(candidates.len(), 3);
    assert!(candidates.iter().all(|row| row["schema_version"] == 2
        && row["provenance"]["generation_surface"] == "hyperagent_web"
        && row["provenance"]["teacher"]["model_revision"] == REVISION
        && row["verification"]["status"] == "pending"));
}

fn assert_teacher_quota_progress(report: &Value) {
    let teacher_completed: u64 = report["taxonomy"]["teacher_imported"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(Value::as_u64)
        .sum();
    assert_eq!(teacher_completed, 3);
    let deficit_total: u64 = report["taxonomy"]["quota_deficits"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(Value::as_u64)
        .sum();
    assert!(
        deficit_total < 250,
        "teacher imports reduce union quota deficits: {report}"
    );
}

#[test]
fn owner_placeholders_fail_closed_before_web_export() {
    let temp = tempfile::tempdir().unwrap();
    let config = workspace_root().join("config/sft-generation.v1.json");
    let rights = write_rights(temp.path(), "approved", true);
    let state = temp.path().join("placeholder-state");
    let raw = temp.path().join("placeholder-raw");
    fs::create_dir(&raw).unwrap();
    assert_success(&run_generate(&plan_args(&config, &state)));
    let output = run_generate(&export_args(
        ExportCli {
            config: &config,
            state: &state,
            raw: &raw,
            rights: &rights,
        },
        "batch-000001",
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("explicitly owner-configured"));
}

fn assert_rights_rejected(config: &Path, state: &Path, raw: &Path, rights: &Path) {
    let output = run_generate(&export_args(
        ExportCli {
            config,
            state,
            raw,
            rights,
        },
        "batch-000001",
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("do not approve generation"));
}

fn assert_pack_exported(config: &Path, state: &Path, raw: &Path, rights: &Path) {
    let cli = ExportCli {
        config,
        state,
        raw,
        rights,
    };
    assert_success(&run_generate(&export_args(cli, "batch-000001")));
    let pack_text = fs::read_to_string(raw.join("batch-000001-export/task-pack.json")).unwrap();
    let pack: Value = serde_json::from_str(&pack_text).unwrap();
    assert_eq!(pack["tasks"].as_array().unwrap().len(), 3);
    assert!(
        fs::read_to_string(raw.join("batch-000001-export/download-instructions.md"))
            .unwrap()
            .contains("no live generation")
            || pack_text.contains("DeepSeek V4.1 Flash")
    );
}

#[test]
fn exact_channel_rights_gate_export_and_are_never_inherited() {
    let temp = tempfile::tempdir().unwrap();
    let config = write_config(temp.path());
    let raw = temp.path().join("raw");
    fs::create_dir(&raw).unwrap();
    let state = temp.path().join("state");
    assert_success(&run_generate(&plan_args(&config, &state)));
    for rights in [
        workspace_root().join("rights/teacher-channels.v1.json"),
        write_rights(temp.path(), "approved", true),
    ] {
        assert_rights_rejected(&config, &state, &raw, &rights);
    }
    assert!(!raw.join("batch-000001-export").exists());

    let approved = write_rights(temp.path(), "approved", false);
    assert_pack_exported(&config, &state, &raw, &approved);
    let retry = run_generate(&export_args(
        ExportCli {
            config: &config,
            state: &state,
            raw: &raw,
            rights: &approved,
        },
        "batch-000001",
    ));
    assert!(!retry.status.success());
    assert!(String::from_utf8_lossy(&retry.stderr).contains("already has an exported task pack"));
    let report = report_json(&config, &state);
    assert!(
        report.to_string().contains("retry_refused"),
        "duplicate export retry is auditable in the ledger"
    );
}

#[test]
fn web_task_pack_prompts_use_seed_driven_scenario_generation() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let config: euthymia_generate::GenerationConfig =
        serde_json::from_str(&fs::read_to_string(&fixture.config).unwrap()).unwrap();
    let taxonomy = euthymia_generate::taxonomy::load_taxonomy(&config, &workspace_root()).unwrap();
    let plan = euthymia_generate::plan::build_plan(
        &taxonomy,
        config.campaign.target_candidates,
        config.campaign.batch_size,
        config.seed,
    )
    .unwrap();
    let slots = plan.slots(0, 3).unwrap();
    for (task, slot) in fixture.pack["tasks"].as_array().unwrap().iter().zip(&slots) {
        assert_eq!(
            task["user_message"],
            euthymia_generate::procedural::slot_user_message(slot, config.seed)
        );
    }
}

#[test]
fn valid_artifact_imports_v2_teacher_rows_and_idempotent_reimport_does_not_drift() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (records, manifest, artifact_hash, evidence) =
        write_standard_artifact(temp.path(), &fixture, "episodes.jsonl", &[0, 1, 2]);
    assert_success(&run_generate(&ingest_args(
        &fixture,
        &records,
        &manifest,
        Some(&evidence),
    )));

    let import_dir = fixture
        .raw
        .join(format!("batch-000001-import-{}", &artifact_hash[..12]));
    assert_valid_candidates(&import_dir);
    let run = read_import_run(&fixture, &artifact_hash);
    assert_eq!(run["training_eligible"], false);
    assert_eq!(run["export_eligible"], false);
    assert_eq!(run["quarantined"], false);
    assert!(import_dir.join("original-records.jsonl").exists());
    let report_before = report_json(&fixture.config, &fixture.state);
    assert_teacher_quota_progress(&report_before);

    let again = run_generate(&ingest_args(&fixture, &records, &manifest, Some(&evidence)));
    assert_success(&again);
    assert!(String::from_utf8_lossy(&again.stdout).contains("idempotent re-import"));
    assert_eq!(
        report_json(&fixture.config, &fixture.state),
        report_before,
        "exact re-import causes no counter, ledger, or telemetry drift"
    );
}

#[test]
fn artifact_import_requires_checkpointed_export_issuance() {
    let temp = tempfile::tempdir().unwrap();
    let source = setup_export(temp.path());
    let (records, manifest, _hash, evidence) =
        write_standard_artifact(temp.path(), &source, "unissued.jsonl", &[0]);
    let fresh_state = temp.path().join("unissued-state");
    let fresh_raw = temp.path().join("unissued-raw");
    fs::create_dir(&fresh_raw).unwrap();
    assert_success(&run_generate(&plan_args(&source.config, &fresh_state)));
    let unissued = ExportFixture {
        state: fresh_state,
        raw: fresh_raw,
        config: source.config.clone(),
        rights: source.rights.clone(),
        pack_path: source.pack_path.clone(),
        pack: source.pack.clone(),
    };
    let output = run_generate(&ingest_args(
        &unissued,
        &records,
        &manifest,
        Some(&evidence),
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not issued"));
}

fn assert_revisionless_import_quarantined(fixture: &ExportFixture, temp: &Path) {
    let (records, manifest, hash, _default_evidence) =
        write_standard_artifact(temp, fixture, "revisionless.jsonl", &[1]);
    let mut spec = provider_spec(temp, &hash, "revisionless.jsonl");
    spec.revision = None;
    let evidence = write_provider_evidence(spec);
    assert_success(&run_generate(&ingest_args(
        fixture,
        &records,
        &manifest,
        Some(&evidence),
    )));
    assert_eq!(read_import_run(fixture, &hash)["quarantined"], true);
    let import_dir = fixture
        .raw
        .join(format!("batch-000001-import-{}", &hash[..12]));
    let imported_row: Value = serde_json::from_str(
        fs::read_to_string(import_dir.join("candidates.jsonl"))
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    assert!(imported_row["provenance"]["teacher"]["model_revision"].is_null());
    assert!(imported_row["provenance"]["teacher"]["provider_evidence"].is_object());
}

#[test]
fn missing_provider_evidence_quarantines_and_live_execution_is_fail_closed() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (records, manifest, artifact_hash, _evidence) =
        write_standard_artifact(temp.path(), &fixture, "episodes.jsonl", &[0]);
    assert_success(&run_generate(&ingest_args(
        &fixture, &records, &manifest, None,
    )));
    assert_eq!(
        read_import_run(&fixture, &artifact_hash)["quarantined"],
        true
    );
    assert_revisionless_import_quarantined(&fixture, temp.path());
    let output = run_generate(&["live-teacher".into()]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not implemented"));
}

#[test]
fn thread_only_provider_evidence_quarantines_and_is_not_copied_into_rows() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (records, manifest, hash, evidence) =
        write_standard_artifact(temp.path(), &fixture, "thread-only.jsonl", &[0]);
    mutate_provider_evidence(&evidence, |evidence_json| {
        evidence_json["records_artifact_sha256"] = Value::Null;
    });

    assert_success(&run_generate(&ingest_args(
        &fixture,
        &records,
        &manifest,
        Some(&evidence),
    )));
    assert_eq!(read_import_run(&fixture, &hash)["quarantined"], true);
    let import_dir = fixture
        .raw
        .join(format!("batch-000001-import-{}", &hash[..12]));
    let imported_row: Value = serde_json::from_str(
        fs::read_to_string(import_dir.join("candidates.jsonl"))
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    assert!(imported_row["provenance"]["teacher"]["provider_evidence"].is_null());
}

#[test]
fn unchanged_jsonl_with_altered_evidence_is_rejected_without_rewriting_import() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (records, manifest, hash, evidence) =
        write_standard_artifact(temp.path(), &fixture, "stable.jsonl", &[0, 1, 2]);
    assert_success(&run_generate(&ingest_args(
        &fixture,
        &records,
        &manifest,
        Some(&evidence),
    )));
    let import_dir = fixture
        .raw
        .join(format!("batch-000001-import-{}", &hash[..12]));
    let candidates_before = fs::read(import_dir.join("candidates.jsonl")).unwrap();
    let run_before = fs::read(import_dir.join("run.json")).unwrap();
    let report_before = report_json(&fixture.config, &fixture.state);

    mutate_provider_evidence(&evidence, |evidence_json| {
        evidence_json["source"] = "altered evidence source after import".into();
    });
    let output = run_generate(&ingest_args(&fixture, &records, &manifest, Some(&evidence)));

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("provider evidence digest conflicts"));
    assert_eq!(
        fs::read(import_dir.join("candidates.jsonl")).unwrap(),
        candidates_before
    );
    assert_eq!(fs::read(import_dir.join("run.json")).unwrap(), run_before);
    let report_after = report_json(&fixture.config, &fixture.state);
    assert_eq!(
        report_after["telemetry"]["teacher_imported_rows"],
        report_before["telemetry"]["teacher_imported_rows"]
    );
}

#[test]
fn serialized_task_pack_over_input_limit_fails_before_export_commit() {
    let temp = tempfile::tempdir().unwrap();
    let config = write_config(temp.path());
    mutate_json_file(&config, |config_json| {
        config_json["limits"]["max_task_bytes"] = 4096.into();
        config_json["limits"]["max_input_bytes"] = 4096.into();
    });
    let rights = write_rights(temp.path(), "approved", false);
    let state = temp.path().join("oversize-state");
    let raw = temp.path().join("oversize-raw");
    fs::create_dir(&raw).unwrap();
    assert_success(&run_generate(&plan_args(&config, &state)));

    let output = run_generate(&export_args(
        ExportCli {
            config: &config,
            state: &state,
            raw: &raw,
            rights: &rights,
        },
        "batch-000001",
    ));

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("serialized task pack"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!raw.join("batch-000001-export").exists());
    let report = report_json(&config, &state);
    assert_eq!(report["telemetry"]["exported"], 0);
    assert_eq!(report["budget"]["ledger"].as_array().unwrap().len(), 0);
}
