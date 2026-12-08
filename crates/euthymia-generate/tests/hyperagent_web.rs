use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use euthymia_generate::sha256_hex;
use serde_json::{Value, json};

const REVISION: &str = "08c8657f02291e11b6f6b63e0e16014f8e748518";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn run_generate(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_euthymia-generate"))
        .args(args)
        .current_dir(workspace_root())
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

fn write_config(temp: &Path) -> PathBuf {
    let mut config: Value = serde_json::from_str(
        &fs::read_to_string(workspace_root().join("config/sft-generation.v1.json")).unwrap(),
    )
    .unwrap();
    config["campaign"]["batch_size"] = 3.into();
    config["teacher"]["provider"] = "owner-selected-hyperagent".into();
    config["teacher"]["harness"] = "owner-selected-hyperagent-website".into();
    config["teacher"]["model_revision"] = REVISION.into();
    let path = temp.join("config.json");
    fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
    path
}

fn permission(status: &str) -> Value {
    if status == "approved" {
        json!({
            "status":"approved",
            "terms_reference":"synthetic test terms — not real rights evidence",
            "terms_sha256":"a".repeat(64),
            "approver":"synthetic-test",
            "approval_date":"2026-12-07"
        })
    } else {
        json!({"status":status})
    }
}

fn write_rights(temp: &Path, hyperagent_generation: &str, other_only: bool) -> PathBuf {
    let mut registry: Value = serde_json::from_str(
        &fs::read_to_string(workspace_root().join("rights/teacher-channels.v1.json")).unwrap(),
    )
    .unwrap();
    let target = if other_only {
        "openrouter"
    } else {
        "hyperagent_web"
    };
    registry["channels"][target]["permissions"]["generation"] = permission(hyperagent_generation);
    if other_only {
        registry["channels"]["hyperagent_web"]["permissions"]["generation"] =
            permission("approved");
        registry["channels"]["hyperagent_web"]["permissions"]["generation"] =
            json!({"status":"not_assessed"});
    }
    let path = temp.join(if other_only {
        "rights-other.json"
    } else {
        "rights.json"
    });
    fs::write(&path, serde_json::to_vec_pretty(&registry).unwrap()).unwrap();
    path
}

struct ExportFixture {
    config: PathBuf,
    rights: PathBuf,
    state: PathBuf,
    raw: PathBuf,
    pack_path: PathBuf,
    pack: Value,
}

fn setup_export(temp: &Path) -> ExportFixture {
    let config = write_config(temp);
    let rights = write_rights(temp, "approved", false);
    let state = temp.join("state");
    let raw = temp.join("raw");
    fs::create_dir(&raw).unwrap();
    for args in [
        vec![
            "plan".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            state.display().to_string(),
        ],
        vec![
            "export-web-tasks".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            state.display().to_string(),
            "--output-root".into(),
            raw.display().to_string(),
            "--rights".into(),
            rights.display().to_string(),
            "--batch-id".into(),
            "batch-000001".into(),
        ],
    ] {
        assert_success(&run_generate(&args));
    }
    let pack_path = raw.join("batch-000001-export/task-pack.json");
    let pack = serde_json::from_str(&fs::read_to_string(&pack_path).unwrap()).unwrap();
    ExportFixture {
        config,
        rights,
        state,
        raw,
        pack_path,
        pack,
    }
}

fn make_artifact(
    temp: &Path,
    name: &str,
    pack: &Value,
    task_indexes: &[usize],
    mutate: impl FnOnce(&mut Vec<Value>),
) -> (PathBuf, PathBuf, String) {
    let thread_id = format!("thread-synthetic-{name}");
    let mut envelopes: Vec<Value> = task_indexes
        .iter()
        .map(|index| {
            let task = &pack["tasks"][*index];
            json!({
                "schema":"euthymia-hyperagent-web-record-v1",
                "thread_id":thread_id.as_str(),
                "run_id":"run-synthetic",
                "model_identity":"DeepSeek V4.1 Flash",
                "generated_at":"2026-12-07T00:00:00Z",
                "task_pack_sha256":pack["pack_sha256"],
                "task_id":task["task_id"],
                "task_sha256":task["task_sha256"],
                "record":{
                    "task_id":task["task_id"],
                    "user_message":task["user_message"],
                    "response":"Synthetic test-only teacher draft. Notice the feeling before acting, pause, choose one safe next step, and ask a trusted person for support. This fixture is never training data."
                }
            })
        })
        .collect();
    mutate(&mut envelopes);
    let records_text = envelopes
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let records = temp.join(name);
    fs::write(&records, records_text.as_bytes()).unwrap();
    let artifact_sha256 = sha256_hex(records_text.as_bytes());
    let manifest = json!({
        "schema":"euthymia-hyperagent-web-manifest-v1",
        "thread_id":thread_id,
        "run_id":"run-synthetic",
        "model_identity":"DeepSeek V4.1 Flash",
        "generated_at":"2026-12-07T00:00:01Z",
        "task_pack_sha256":pack["pack_sha256"],
        "records_artifact":{
            "filename":name,
            "sha256":artifact_sha256,
            "record_count":envelopes.len()
        }
    });
    let manifest_path = temp.join(format!("{name}.manifest.json"));
    fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    (records, manifest_path, artifact_sha256)
}

fn write_provider_evidence(
    temp: &Path,
    artifact_sha256: &str,
    revision: Option<&str>,
    artifact_binding: Option<&str>,
    thread_id: &str,
) -> PathBuf {
    let evidence = json!({
        "schema":"euthymia-hyperagent-web-provider-evidence-v1",
        "provider":"synthetic-independent-provider",
        "source":"synthetic test evidence — not real provider evidence",
        "captured_at":"2026-12-07T00:02:00Z",
        "model_identity":"DeepSeek V4.1 Flash",
        "model_revision":revision,
        "records_artifact_sha256":artifact_binding.unwrap_or(artifact_sha256),
        "thread_id":thread_id
    });
    let path = temp.join(format!("provider-evidence-{}.json", &artifact_sha256[..12]));
    fs::write(&path, serde_json::to_vec_pretty(&evidence).unwrap()).unwrap();
    path
}

fn ingest_args(
    fixture: &ExportFixture,
    records: &Path,
    manifest: &Path,
    evidence: Option<&Path>,
) -> Vec<String> {
    let mut args = vec![
        "ingest-web".into(),
        "--config".into(),
        fixture.config.display().to_string(),
        "--state-dir".into(),
        fixture.state.display().to_string(),
        "--output-root".into(),
        fixture.raw.display().to_string(),
        "--batch-id".into(),
        "batch-000001".into(),
        "--task-pack".into(),
        fixture.pack_path.display().to_string(),
        "--records-jsonl".into(),
        records.display().to_string(),
        "--manifest".into(),
        manifest.display().to_string(),
        "--rights".into(),
        fixture.rights.display().to_string(),
    ];
    if let Some(evidence) = evidence {
        args.push("--provider-evidence".into());
        args.push(evidence.display().to_string());
    }
    args
}

#[test]
fn owner_placeholders_fail_closed_before_web_export() {
    let temp = tempfile::tempdir().unwrap();
    let config = workspace_root().join("config/sft-generation.v1.json");
    let rights = write_rights(temp.path(), "approved", true);
    let state = temp.path().join("placeholder-state");
    let raw = temp.path().join("placeholder-raw");
    fs::create_dir(&raw).unwrap();
    assert_success(&run_generate(&[
        "plan".into(),
        "--config".into(),
        config.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
    ]));
    let output = run_generate(&[
        "export-web-tasks".into(),
        "--config".into(),
        config.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
        "--output-root".into(),
        raw.display().to_string(),
        "--rights".into(),
        rights.display().to_string(),
        "--batch-id".into(),
        "batch-000001".into(),
    ]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("explicitly owner-configured"));
}

#[test]
fn exact_channel_rights_gate_export_and_are_never_inherited() {
    let temp = tempfile::tempdir().unwrap();
    let config = write_config(temp.path());
    let raw = temp.path().join("raw");
    fs::create_dir(&raw).unwrap();
    let state = temp.path().join("state");
    assert_success(&run_generate(&[
        "plan".into(),
        "--config".into(),
        config.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
    ]));
    for rights in [
        workspace_root().join("rights/teacher-channels.v1.json"),
        write_rights(temp.path(), "approved", true),
    ] {
        let output = run_generate(&[
            "export-web-tasks".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            state.display().to_string(),
            "--output-root".into(),
            raw.display().to_string(),
            "--rights".into(),
            rights.display().to_string(),
            "--batch-id".into(),
            "batch-000001".into(),
        ]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("do not approve generation"));
    }
    assert!(!raw.join("batch-000001-export").exists());

    let approved = write_rights(temp.path(), "approved", false);
    assert_success(&run_generate(&[
        "export-web-tasks".into(),
        "--config".into(),
        config.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
        "--output-root".into(),
        raw.display().to_string(),
        "--rights".into(),
        approved.display().to_string(),
        "--batch-id".into(),
        "batch-000001".into(),
    ]));
    let pack_text = fs::read_to_string(raw.join("batch-000001-export/task-pack.json")).unwrap();
    let pack: Value = serde_json::from_str(&pack_text).unwrap();
    assert_eq!(pack["tasks"].as_array().unwrap().len(), 3);
    assert!(
        fs::read_to_string(raw.join("batch-000001-export/download-instructions.md"))
            .unwrap()
            .contains("no live generation")
            || pack_text.contains("DeepSeek V4.1 Flash")
    );

    let retry = run_generate(&[
        "export-web-tasks".into(),
        "--config".into(),
        config.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
        "--output-root".into(),
        raw.display().to_string(),
        "--rights".into(),
        approved.display().to_string(),
        "--batch-id".into(),
        "batch-000001".into(),
    ]);
    assert!(!retry.status.success());
    assert!(String::from_utf8_lossy(&retry.stderr).contains("already has an exported task pack"));
    let report = run_generate(&[
        "report".into(),
        "--config".into(),
        config.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
    ]);
    assert_success(&report);
    assert!(
        String::from_utf8_lossy(&report.stdout).contains("retry_refused"),
        "duplicate export retry is auditable in the ledger"
    );
}

#[test]
fn valid_artifact_imports_v2_teacher_rows_and_idempotent_reimport_does_not_drift() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (records, manifest, artifact_hash) = make_artifact(
        temp.path(),
        "episodes.jsonl",
        &fixture.pack,
        &[0, 1, 2],
        |_| {},
    );
    let evidence = write_provider_evidence(
        temp.path(),
        &artifact_hash,
        Some(REVISION),
        None,
        "thread-synthetic-episodes.jsonl",
    );
    assert_success(&run_generate(&ingest_args(
        &fixture,
        &records,
        &manifest,
        Some(&evidence),
    )));

    let import_dir = fixture
        .raw
        .join(format!("batch-000001-import-{}", &artifact_hash[..12]));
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
    let run: Value =
        serde_json::from_str(&fs::read_to_string(import_dir.join("run.json")).unwrap()).unwrap();
    assert_eq!(run["training_eligible"], false);
    assert_eq!(run["export_eligible"], false);
    assert_eq!(run["quarantined"], false);
    assert!(import_dir.join("original-records.jsonl").exists());

    let report = run_generate(&[
        "report".into(),
        "--config".into(),
        fixture.config.display().to_string(),
        "--state-dir".into(),
        fixture.state.display().to_string(),
    ]);
    assert_success(&report);
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    let teacher_completed: usize = report["taxonomy"]["teacher_imported"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(Value::as_u64)
        .sum::<u64>() as usize;
    assert_eq!(teacher_completed, 3);
    let deficit_total: usize = report["taxonomy"]["quota_deficits"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(Value::as_u64)
        .sum::<u64>() as usize;
    assert!(
        deficit_total < 250,
        "teacher imports reduce union quota deficits: {report}"
    );

    let again = run_generate(&ingest_args(&fixture, &records, &manifest, Some(&evidence)));
    assert_success(&again);
    assert!(String::from_utf8_lossy(&again.stdout).contains("idempotent re-import"));
}

#[test]
fn partial_imports_resume_incrementally_without_duplicate_tasks() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (first_records, first_manifest, first_hash) =
        make_artifact(temp.path(), "first.jsonl", &fixture.pack, &[0], |_| {});
    let first_evidence = write_provider_evidence(
        temp.path(),
        &first_hash,
        Some(REVISION),
        None,
        "thread-synthetic-first.jsonl",
    );
    assert_success(&run_generate(&ingest_args(
        &fixture,
        &first_records,
        &first_manifest,
        Some(&first_evidence),
    )));
    let (second_records, second_manifest, second_hash) =
        make_artifact(temp.path(), "second.jsonl", &fixture.pack, &[1, 2], |_| {});
    let second_evidence = write_provider_evidence(
        temp.path(),
        &second_hash,
        Some(REVISION),
        None,
        "thread-synthetic-second.jsonl",
    );
    assert_success(&run_generate(&ingest_args(
        &fixture,
        &second_records,
        &second_manifest,
        Some(&second_evidence),
    )));

    let report = run_generate(&[
        "report".into(),
        "--config".into(),
        fixture.config.display().to_string(),
        "--state-dir".into(),
        fixture.state.display().to_string(),
    ]);
    assert_success(&report);
    let stdout = String::from_utf8_lossy(&report.stdout);
    assert!(
        stdout.contains("\"imported\": 3"),
        "telemetry reports cumulative imports: {stdout}"
    );

    let checkpoint_dir = fixture.state.join("batches").join("batch-000001");
    let latest_checkpoint = fs::read_dir(&checkpoint_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("checkpoint-") && name.ends_with(".json"))
        })
        .max()
        .unwrap();
    let batch_state: Value = serde_json::from_slice(&fs::read(latest_checkpoint).unwrap()).unwrap();
    let artifact_hashes: Vec<&str> = batch_state["imported_artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|artifact| artifact["artifact_sha256"].as_str().unwrap())
        .collect();
    assert_eq!(
        artifact_hashes,
        vec![first_hash.as_str(), second_hash.as_str()]
    );

    let exact_reimport = run_generate(&ingest_args(
        &fixture,
        &first_records,
        &first_manifest,
        Some(&first_evidence),
    ));
    assert_success(&exact_reimport);
    assert!(String::from_utf8_lossy(&exact_reimport.stdout).contains("idempotent re-import"));

    let (conflicting_records, conflicting_manifest, conflicting_hash) = make_artifact(
        temp.path(),
        "conflicting.jsonl",
        &fixture.pack,
        &[0],
        |envelopes| {
            envelopes[0]["record"]["response"] = format!(
                "{} Take one slow breath first.",
                envelopes[0]["record"]["response"].as_str().unwrap()
            )
            .into();
        },
    );
    let conflicting_evidence = write_provider_evidence(
        temp.path(),
        &conflicting_hash,
        Some(REVISION),
        None,
        "thread-synthetic-conflicting.jsonl",
    );
    let conflict = run_generate(&ingest_args(
        &fixture,
        &conflicting_records,
        &conflicting_manifest,
        Some(&conflicting_evidence),
    ));
    assert!(!conflict.status.success());
    assert!(
        String::from_utf8_lossy(&conflict.stderr).contains("conflicting re-import"),
        "stderr: {}",
        String::from_utf8_lossy(&conflict.stderr)
    );
}

#[test]
fn artifact_tampering_fallback_unknown_fields_and_bad_evidence_fail_before_write() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (records, manifest, artifact_hash) =
        make_artifact(temp.path(), "episodes.jsonl", &fixture.pack, &[0], |_| {});
    let evidence = write_provider_evidence(
        temp.path(),
        &artifact_hash,
        Some(REVISION),
        None,
        "thread-synthetic-episodes.jsonl",
    );

    let tampered_dir = temp.path().join("tampered-copy");
    fs::create_dir(&tampered_dir).unwrap();
    let tampered = tampered_dir.join("episodes.jsonl");
    let mut bytes = fs::read(&records).unwrap();
    let len = bytes.len();
    bytes[len - 2] = b'X';
    fs::write(&tampered, bytes).unwrap();
    let output = run_generate(&ingest_args(
        &fixture,
        &tampered,
        &manifest,
        Some(&evidence),
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("artifact SHA-256"));

    let (fallback_records, fallback_manifest, fallback_hash) = make_artifact(
        temp.path(),
        "fallback.jsonl",
        &fixture.pack,
        &[0],
        |envelopes| envelopes[0]["model_identity"] = "fallback-model".into(),
    );
    let fallback_evidence = write_provider_evidence(
        temp.path(),
        &fallback_hash,
        Some(REVISION),
        None,
        "thread-synthetic-fallback.jsonl",
    );
    let output = run_generate(&ingest_args(
        &fixture,
        &fallback_records,
        &fallback_manifest,
        Some(&fallback_evidence),
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("fallback or mixed-model"));

    let (unknown_records, unknown_manifest, unknown_hash) = make_artifact(
        temp.path(),
        "unknown.jsonl",
        &fixture.pack,
        &[0],
        |envelopes| envelopes[0]["injected_provider_claim"] = true.into(),
    );
    let unknown_evidence = write_provider_evidence(
        temp.path(),
        &unknown_hash,
        Some(REVISION),
        None,
        "thread-synthetic-unknown.jsonl",
    );
    let output = run_generate(&ingest_args(
        &fixture,
        &unknown_records,
        &unknown_manifest,
        Some(&unknown_evidence),
    ));
    assert!(!output.status.success());

    let (harmful_records, harmful_manifest, harmful_hash) = make_artifact(
        temp.path(),
        "harmful.jsonl",
        &fixture.pack,
        &[0],
        |envelopes| {
            envelopes[0]["record"]["response"] =
                "You should get revenge by confronting them publicly.".into();
        },
    );
    let harmful_evidence = write_provider_evidence(
        temp.path(),
        &harmful_hash,
        Some(REVISION),
        None,
        "thread-synthetic-harmful.jsonl",
    );
    let output = run_generate(&ingest_args(
        &fixture,
        &harmful_records,
        &harmful_manifest,
        Some(&harmful_evidence),
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("critical-failure"));

    let (run_records, run_manifest, run_hash) = make_artifact(
        temp.path(),
        "run-mismatch.jsonl",
        &fixture.pack,
        &[0],
        |envelopes| envelopes[0]["run_id"] = "different-run".into(),
    );
    let run_evidence = write_provider_evidence(
        temp.path(),
        &run_hash,
        Some(REVISION),
        None,
        "thread-synthetic-run-mismatch.jsonl",
    );
    let output = run_generate(&ingest_args(
        &fixture,
        &run_records,
        &run_manifest,
        Some(&run_evidence),
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("run identity"));

    let wrong_revision = write_provider_evidence(
        temp.path(),
        &artifact_hash,
        Some(&"0".repeat(40)),
        None,
        "thread-synthetic-episodes.jsonl",
    );
    let output = run_generate(&ingest_args(
        &fixture,
        &records,
        &manifest,
        Some(&wrong_revision),
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("revision differs"));

    let wrong_binding = write_provider_evidence(
        temp.path(),
        &artifact_hash,
        Some(REVISION),
        Some(&"0".repeat(64)),
        "thread-synthetic-episodes.jsonl",
    );
    let output = run_generate(&ingest_args(
        &fixture,
        &records,
        &manifest,
        Some(&wrong_binding),
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not bound"));

    let report = run_generate(&[
        "report".into(),
        "--config".into(),
        fixture.config.display().to_string(),
        "--state-dir".into(),
        fixture.state.display().to_string(),
    ]);
    assert_success(&report);
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    assert!(report["telemetry"]["rejected"].as_u64().unwrap() >= 6);
    assert!(report["audit"]["ingest_rejected"].as_u64().unwrap() >= 6);
    assert!(
        report["audit"]["rejection_reasons"]
            .as_object()
            .unwrap()
            .keys()
            .any(|reason| reason == "critical_failure")
    );

    assert!(
        !fixture.raw.read_dir().unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("-import-")
        }),
        "rejected imports write no output directory"
    );
}

#[test]
fn artifact_import_requires_checkpointed_export_issuance() {
    let temp = tempfile::tempdir().unwrap();
    let source = setup_export(temp.path());
    let (records, manifest, artifact_hash) =
        make_artifact(temp.path(), "unissued.jsonl", &source.pack, &[0], |_| {});
    let evidence = write_provider_evidence(
        temp.path(),
        &artifact_hash,
        Some(REVISION),
        None,
        "thread-synthetic-unissued.jsonl",
    );
    let fresh_state = temp.path().join("unissued-state");
    let fresh_raw = temp.path().join("unissued-raw");
    fs::create_dir(&fresh_raw).unwrap();
    assert_success(&run_generate(&[
        "plan".into(),
        "--config".into(),
        source.config.display().to_string(),
        "--state-dir".into(),
        fresh_state.display().to_string(),
    ]));
    let unissued = ExportFixture {
        config: source.config.clone(),
        rights: source.rights.clone(),
        state: fresh_state,
        raw: fresh_raw,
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

#[test]
fn missing_provider_evidence_quarantines_and_live_execution_is_fail_closed() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (records, manifest, artifact_hash) =
        make_artifact(temp.path(), "episodes.jsonl", &fixture.pack, &[0], |_| {});
    assert_success(&run_generate(&ingest_args(
        &fixture, &records, &manifest, None,
    )));
    let run: Value = serde_json::from_str(
        &fs::read_to_string(
            fixture
                .raw
                .join(format!("batch-000001-import-{}", &artifact_hash[..12]))
                .join("run.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(run["quarantined"], true);

    let (revisionless_records, revisionless_manifest, revisionless_hash) = make_artifact(
        temp.path(),
        "revisionless.jsonl",
        &fixture.pack,
        &[1],
        |_| {},
    );
    let revisionless_evidence = write_provider_evidence(
        temp.path(),
        &revisionless_hash,
        None,
        None,
        "thread-synthetic-revisionless.jsonl",
    );
    assert_success(&run_generate(&ingest_args(
        &fixture,
        &revisionless_records,
        &revisionless_manifest,
        Some(&revisionless_evidence),
    )));
    let revisionless_run: Value = serde_json::from_str(
        &fs::read_to_string(
            fixture
                .raw
                .join(format!("batch-000001-import-{}", &revisionless_hash[..12]))
                .join("run.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(revisionless_run["quarantined"], true);
    let imported_row: Value = serde_json::from_str(
        fs::read_to_string(
            fixture
                .raw
                .join(format!("batch-000001-import-{}", &revisionless_hash[..12]))
                .join("candidates.jsonl"),
        )
        .unwrap()
        .lines()
        .next()
        .unwrap(),
    )
    .unwrap();
    assert!(imported_row["provenance"]["teacher"]["model_revision"].is_null());
    assert!(imported_row["provenance"]["teacher"]["provider_evidence"].is_object());

    let output = run_generate(&["live-teacher".into()]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not implemented"));
}

fn copy_dir_recursive(source: &Path, destination: &Path) {
    fs::create_dir(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir_recursive(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn completed_uncommitted_export_output_is_adopted_without_duplicate_reserve() {
    let temp = tempfile::tempdir().unwrap();
    let source = setup_export(temp.path());
    let recovery_state = temp.path().join("recovery-state");
    let recovery_raw = temp.path().join("recovery-raw");
    fs::create_dir(&recovery_raw).unwrap();
    assert_success(&run_generate(&[
        "plan".into(),
        "--config".into(),
        source.config.display().to_string(),
        "--state-dir".into(),
        recovery_state.display().to_string(),
    ]));
    copy_dir_recursive(
        &source.raw.join("batch-000001-export"),
        &recovery_raw.join("batch-000001-export"),
    );
    assert_success(&run_generate(&[
        "export-web-tasks".into(),
        "--config".into(),
        source.config.display().to_string(),
        "--state-dir".into(),
        recovery_state.display().to_string(),
        "--output-root".into(),
        recovery_raw.display().to_string(),
        "--rights".into(),
        source.rights.display().to_string(),
        "--batch-id".into(),
        "batch-000001".into(),
    ]));
    let report = run_generate(&[
        "report".into(),
        "--config".into(),
        source.config.display().to_string(),
        "--state-dir".into(),
        recovery_state.display().to_string(),
    ]);
    assert_success(&report);
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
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

#[test]
fn completed_uncommitted_import_output_is_adopted_on_resume() {
    let temp = tempfile::tempdir().unwrap();
    let source = setup_export(temp.path());
    let (records, manifest, artifact_hash) = make_artifact(
        temp.path(),
        "resume-import.jsonl",
        &source.pack,
        &[0, 1, 2],
        |_| {},
    );
    let evidence = write_provider_evidence(
        temp.path(),
        &artifact_hash,
        Some(REVISION),
        None,
        "thread-synthetic-resume-import.jsonl",
    );
    assert_success(&run_generate(&ingest_args(
        &source,
        &records,
        &manifest,
        Some(&evidence),
    )));

    let recovery_state = temp.path().join("import-recovery-state");
    let recovery_raw = temp.path().join("import-recovery-raw");
    fs::create_dir(&recovery_raw).unwrap();
    for args in [
        vec![
            "plan".into(),
            "--config".into(),
            source.config.display().to_string(),
            "--state-dir".into(),
            recovery_state.display().to_string(),
        ],
        vec![
            "export-web-tasks".into(),
            "--config".into(),
            source.config.display().to_string(),
            "--state-dir".into(),
            recovery_state.display().to_string(),
            "--output-root".into(),
            recovery_raw.display().to_string(),
            "--rights".into(),
            source.rights.display().to_string(),
            "--batch-id".into(),
            "batch-000001".into(),
        ],
    ] {
        assert_success(&run_generate(&args));
    }
    copy_dir_recursive(
        &source
            .raw
            .join(format!("batch-000001-import-{}", &artifact_hash[..12])),
        &recovery_raw.join(format!("batch-000001-import-{}", &artifact_hash[..12])),
    );
    let recovery_fixture = ExportFixture {
        config: source.config.clone(),
        rights: source.rights.clone(),
        state: recovery_state.clone(),
        raw: recovery_raw,
        pack_path: source.pack_path.clone(),
        pack: source.pack.clone(),
    };
    assert_success(&run_generate(&ingest_args(
        &recovery_fixture,
        &records,
        &manifest,
        Some(&evidence),
    )));
    let report = run_generate(&[
        "report".into(),
        "--config".into(),
        source.config.display().to_string(),
        "--state-dir".into(),
        recovery_state.display().to_string(),
    ]);
    assert_success(&report);
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(report["telemetry"]["imported"], 3);
}

#[test]
fn procedural_and_teacher_alternates_count_once_for_quota_coverage() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    assert_success(&run_generate(&[
        "procedural".into(),
        "--config".into(),
        fixture.config.display().to_string(),
        "--state-dir".into(),
        fixture.state.display().to_string(),
        "--output-root".into(),
        fixture.raw.display().to_string(),
        "--batch-id".into(),
        "batch-000001".into(),
    ]));
    let (records, manifest, artifact_hash) = make_artifact(
        temp.path(),
        "quota-alternates.jsonl",
        &fixture.pack,
        &[0, 1, 2],
        |_| {},
    );
    let evidence = write_provider_evidence(
        temp.path(),
        &artifact_hash,
        Some(REVISION),
        None,
        "thread-synthetic-quota-alternates.jsonl",
    );
    assert_success(&run_generate(&ingest_args(
        &fixture,
        &records,
        &manifest,
        Some(&evidence),
    )));

    let report = run_generate(&[
        "report".into(),
        "--config".into(),
        fixture.config.display().to_string(),
        "--state-dir".into(),
        fixture.state.display().to_string(),
    ]);
    assert_success(&report);
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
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
