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
        let instructions =
            fs::read_to_string(fixture.pack_path.with_file_name("download-instructions.md"))
                .unwrap();
        assert!(instructions.contains(&format!("Select `{label}` exactly.")));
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
