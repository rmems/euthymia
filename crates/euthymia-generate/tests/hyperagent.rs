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
        && row["provenance"]["generation_surface"] == "hyperagent"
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
        workspace_root().join("rights/teacher-channels.v2.json"),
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
fn hyperagent_task_pack_prompts_use_seed_driven_scenario_generation() {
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
    let mut spec = provider_spec(fixture, temp, &hash, "revisionless.jsonl");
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

#[test]
fn each_direct_label_round_trips_through_a_separate_campaign() {
    for label in [
        "DeepSeek V4.1 Flash 1214",
        "DeepSeek V4.1 Flash",
        "DeepSeek V4 Pro",
        "DeepSeek V4 Flash",
        "Kimi K3.1 Pro",
        "Kimi K3",
        "Kimi K2.6",
        "Mistral Large 4",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let fixture = setup_model_export(temp.path(), label);
        assert_eq!(fixture.pack["model_identity"], label);
        let (records, manifest, hash) = make_artifact(
            artifact_spec(temp.path(), "records.jsonl", &fixture.pack, &[0]),
            |_| {},
        );
        assert_success(&run_generate(&ingest_args(
            &fixture, &records, &manifest, None,
        )));
        let run = read_import_run(&fixture, &hash);
        assert_eq!(run["model_identity"], label);
        assert_eq!(run["channel"], "hyperagent");
        assert_import_quarantined(&run);
        let candidates = fixture.raw.join(format!(
            "batch-000001-import-{}/candidates.jsonl",
            &hash[..12]
        ));
        let row: Value = serde_json::from_slice(&fs::read(&candidates).unwrap()).unwrap();
        assert_teacher_provenance(&row, &run, label);
        assert_unreviewed_rejected(temp.path(), candidates);
    }
}

fn assert_import_quarantined(run: &Value) {
    assert_eq!(run["quarantined"], true);
    assert_eq!(run["training_eligible"], false);
    assert_eq!(run["export_eligible"], false);
}

fn assert_teacher_provenance(row: &Value, run: &Value, label: &str) {
    let teacher = &row["provenance"]["teacher"];
    assert_eq!(teacher["model_identity"], label);
    assert_eq!(teacher["channel"], "hyperagent");
    assert_eq!(
        teacher["rights_evidence_sha256"],
        run["rights_registry_sha256"]
    );
    assert!(teacher["model_revision"].is_null());
}

fn assert_unreviewed_rejected(root: &Path, candidates: std::path::PathBuf) {
    use euthymia_verify::{AdmissionConfig, FileScorer, admit_batch};
    let scores = root.join("scores.jsonl");
    fs::write(&scores, "").unwrap();
    let outputs = admit_batch(
        &[candidates],
        &FileScorer::load(&scores).unwrap(),
        &AdmissionConfig {
            batch: "fixture",
            output_root: root,
            report_path: &root.join("report.json"),
            import_manifest: None,
        },
    )
    .unwrap();
    assert!(fs::read(outputs.admitted).unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(outputs.rejected)
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[test]
fn config_and_registry_reject_old_channels_and_unknown_labels() {
    use euthymia_generate::{GenerationConfig, rights::RightsRegistry};
    let registry: Value = serde_json::from_slice(
        &fs::read(workspace_root().join("rights/teacher-channels.v2.json")).unwrap(),
    )
    .unwrap();
    for channel in ["hyperagent_web", "hyperagent_mcp_thread"] {
        let mut cfg = GenerationConfig::default();
        cfg.teacher.channel = channel.into();
        assert!(cfg.validate().is_err());
        let mut invalid = registry.clone();
        invalid["channels"][channel] = invalid["channels"]["hyperagent"].take();
        assert!(serde_json::from_value::<RightsRegistry>(invalid).is_err());
    }
    for label in [
        "Kimi K3 Fast",
        "DeepSeek V4.1 Flash ",
        "unknown",
        euthymia_schema::enums::OPENROUTER_MODEL,
    ] {
        let mut cfg = GenerationConfig::default();
        cfg.teacher.model_identity = label.into();
        assert!(cfg.validate().is_err());
        let mut invalid = registry.clone();
        let models = &mut invalid["channels"]["hyperagent"]["models"];
        models[label] = models["Kimi K3"].take();
        models.as_object_mut().unwrap().remove("Kimi K3");
        assert!(
            serde_json::from_value::<RightsRegistry>(invalid)
                .unwrap()
                .validate()
                .is_err()
        );
    }
}

#[test]
fn model_approval_is_never_shared() {
    let temp = tempfile::tempdir().unwrap();
    let rights = write_rights(temp.path(), "approved", false);
    let registry = euthymia_generate::rights::load_rights(&rights)
        .unwrap()
        .registry;
    let mut config = euthymia_generate::GenerationConfig::default();
    config.teacher.model_revision = Some(REVISION.into());
    registry.require_generation(&config).unwrap();
    config.teacher.model_revision = None;
    config.teacher.model_identity = "DeepSeek V4.1 Flash 1214".into();
    assert!(registry.require_generation(&config).is_err());
}

#[test]
fn mixed_roster_labels_fail_before_import() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (records, manifest, hash) = make_artifact(
        artifact_spec(temp.path(), "mixed.jsonl", &fixture.pack, &[0, 1]),
        |rows| rows[1]["model_identity"] = "Kimi K3".into(),
    );
    let output = run_generate(&ingest_args(&fixture, &records, &manifest, None));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("mixed-model"));
    assert!(
        !fixture
            .raw
            .join(format!("batch-000001-import-{}", &hash[..12]))
            .exists()
    );
}

#[test]
fn duplicate_label_cannot_replace_a_denial_with_an_approval() {
    use euthymia_generate::rights::RightsRegistry;
    let registry =
        fs::read_to_string(workspace_root().join("rights/teacher-channels.v2.json")).unwrap();
    let mut entry = serde_json::from_str::<Value>(&registry).unwrap()["channels"]["hyperagent"]["models"]["Kimi K3"].take();
    entry["permissions"]["generation"] = permission("denied");
    let denied = entry.to_string();
    entry["permissions"]["generation"] = permission("approved");
    let mut document = serde_json::from_str::<Value>(&registry).unwrap();
    document["channels"]["hyperagent"]["models"]["Kimi K3"] = entry;
    let raw = document.to_string().replacen(
        r#""Kimi K3":"#,
        &format!(r#""Kimi K3": {denied}, "Kimi K3":"#),
        1,
    );
    let error = serde_json::from_str::<RightsRegistry>(&raw).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("duplicate Hyperagent label Kimi K3")
    );
}

#[test]
fn revision_pins_must_match_including_absence() {
    let temp = tempfile::tempdir().unwrap();
    let rights = write_rights(temp.path(), "approved", false);
    let mut registry = euthymia_generate::rights::load_rights(&rights)
        .unwrap()
        .registry;
    let mut config = euthymia_generate::GenerationConfig::default();
    assert!(registry.require_generation(&config).is_err());
    registry
        .channels
        .hyperagent
        .models
        .get_mut(&config.teacher.model_identity)
        .unwrap()
        .expected_model_revision = None;
    registry.require_generation(&config).unwrap();
    config.teacher.model_revision = Some(REVISION.into());
    assert!(registry.require_generation(&config).is_err());
}

#[test]
fn kimi_requires_its_own_artifact_bound_provider_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_model_export(temp.path(), "Kimi K3");
    let (records, manifest, hash, evidence) =
        write_standard_artifact(temp.path(), &fixture, "kimi.jsonl", &[0]);
    let mut wrong = provider_spec(&fixture, temp.path(), &hash, "kimi.jsonl");
    wrong.model = "DeepSeek V4.1 Flash";
    let original = fs::read(&evidence).unwrap();
    let wrong_path = write_provider_evidence(wrong);
    let output = run_generate(&ingest_args(
        &fixture,
        &records,
        &manifest,
        Some(&wrong_path),
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("exact expected model"));
    assert!(
        !fixture
            .raw
            .join(format!("batch-000001-import-{}", &hash[..12]))
            .exists()
    );
    fs::write(&evidence, original).unwrap();
    assert_success(&run_generate(&ingest_args(
        &fixture,
        &records,
        &manifest,
        Some(&evidence),
    )));
    assert_eq!(read_import_run(&fixture, &hash)["quarantined"], false);
}
