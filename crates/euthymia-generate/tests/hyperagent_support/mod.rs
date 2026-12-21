use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use euthymia_generate::sha256_hex;
use serde_json::{Value, json};

pub const REVISION: &str = "08c8657f02291e11b6f6b63e0e16014f8e748518";

pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

pub fn run_generate(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_euthymia-generate"))
        .args(args)
        .current_dir(workspace_root())
        .output()
        .expect("euthymia-generate runs")
}

pub fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "command failed:\nstdout {}\nstderr {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

pub fn write_config(temp: &Path) -> PathBuf {
    write_model_config(temp, "DeepSeek V4.1 Flash")
}

fn write_model_config(temp: &Path, label: &str) -> PathBuf {
    let mut config: Value = serde_json::from_str(
        &fs::read_to_string(workspace_root().join("config/sft-generation.v2.json")).unwrap(),
    )
    .unwrap();
    config["campaign"]["batch_size"] = 3.into();
    config["teacher"]["model_identity"] = label.into();
    config["teacher"]["model_revision"] = REVISION.into();
    let path = temp.join("config.json");
    fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
    path
}

pub fn permission(status: &str) -> Value {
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

pub fn write_rights(temp: &Path, hyperagent_generation: &str, other_only: bool) -> PathBuf {
    write_model_rights(
        temp,
        "DeepSeek V4.1 Flash",
        hyperagent_generation,
        other_only,
    )
}

fn write_model_rights(
    temp: &Path,
    label: &str,
    hyperagent_generation: &str,
    other_only: bool,
) -> PathBuf {
    let mut registry: Value = serde_json::from_str(
        &fs::read_to_string(workspace_root().join("rights/teacher-channels.v2.json")).unwrap(),
    )
    .unwrap();
    let model = &mut registry["channels"]["hyperagent"]["models"][label];
    model["expected_model_revision"] = REVISION.into();
    if other_only {
        registry["channels"]["openrouter"]["permissions"]["generation"] =
            permission(hyperagent_generation);
    } else {
        model["permissions"]["generation"] = permission(hyperagent_generation);
    }
    let path = temp.join(if other_only {
        "rights-other.json"
    } else {
        "rights.json"
    });
    fs::write(&path, serde_json::to_vec_pretty(&registry).unwrap()).unwrap();
    path
}

pub struct ExportFixture {
    pub config: PathBuf,
    pub rights: PathBuf,
    pub state: PathBuf,
    pub raw: PathBuf,
    pub pack_path: PathBuf,
    pub pack: Value,
}

pub struct ExportCli<'a> {
    pub config: &'a Path,
    pub state: &'a Path,
    pub raw: &'a Path,
    pub rights: &'a Path,
}

impl ExportFixture {
    pub fn cli(&self) -> ExportCli<'_> {
        ExportCli {
            config: &self.config,
            state: &self.state,
            raw: &self.raw,
            rights: &self.rights,
        }
    }
}

pub fn plan_args(config: &Path, state: &Path) -> Vec<String> {
    vec![
        "plan".into(),
        "--config".into(),
        config.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
    ]
}

pub fn export_args(paths: ExportCli<'_>, batch: &str) -> Vec<String> {
    vec![
        "export-hyperagent-tasks".into(),
        "--config".into(),
        paths.config.display().to_string(),
        "--state-dir".into(),
        paths.state.display().to_string(),
        "--output-root".into(),
        paths.raw.display().to_string(),
        "--rights".into(),
        paths.rights.display().to_string(),
        "--batch-id".into(),
        batch.into(),
    ]
}

pub fn procedural_args(config: &Path, state: &Path, raw: &Path, batch: &str) -> Vec<String> {
    vec![
        "procedural".into(),
        "--config".into(),
        config.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
        "--output-root".into(),
        raw.display().to_string(),
        "--batch-id".into(),
        batch.into(),
    ]
}

pub fn report_json(config: &Path, state: &Path) -> Value {
    let output = run_generate(&[
        "report".into(),
        "--config".into(),
        config.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
    ]);
    assert_success(&output);
    serde_json::from_slice(&output.stdout).unwrap()
}

pub fn setup_export(temp: &Path) -> ExportFixture {
    setup_model_export(temp, "DeepSeek V4.1 Flash")
}

pub fn setup_model_export(temp: &Path, label: &str) -> ExportFixture {
    let config = write_model_config(temp, label);
    let rights = write_model_rights(temp, label, "approved", false);
    let state = temp.join("state");
    let raw = temp.join("raw");
    fs::create_dir(&raw).unwrap();
    assert_success(&run_generate(&plan_args(&config, &state)));
    let fixture = ExportFixture {
        config,
        rights,
        state,
        raw,
        pack_path: PathBuf::new(),
        pack: Value::Null,
    };
    assert_success(&run_generate(&export_args(fixture.cli(), "batch-000001")));
    let pack_path = fixture.raw.join("batch-000001-export/task-pack.json");
    let pack = serde_json::from_str(&fs::read_to_string(&pack_path).unwrap()).unwrap();
    ExportFixture {
        pack_path,
        pack,
        ..fixture
    }
}

pub struct ArtifactSpec<'a> {
    pub temp: &'a Path,
    pub name: &'a str,
    pub pack: &'a Value,
    pub task_indexes: &'a [usize],
}

pub fn artifact_spec<'a>(
    temp: &'a Path,
    name: &'a str,
    pack: &'a Value,
    task_indexes: &'a [usize],
) -> ArtifactSpec<'a> {
    ArtifactSpec {
        temp,
        name,
        pack,
        task_indexes,
    }
}

fn envelope(thread_id: &str, pack: &Value, index: usize) -> Value {
    let task = &pack["tasks"][index];
    json!({
        "schema":"euthymia-hyperagent-record-v1",
        "thread_id":thread_id,
        "run_id":"run-synthetic",
        "model_identity":pack["model_identity"],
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
}

fn write_artifact_manifest(
    spec: &ArtifactSpec<'_>,
    thread_id: &str,
    artifact_sha256: &str,
    record_count: usize,
) -> PathBuf {
    let manifest = json!({
        "schema":"euthymia-hyperagent-manifest-v1",
        "thread_id":thread_id,
        "run_id":"run-synthetic",
        "model_identity":spec.pack["model_identity"],
        "generated_at":"2026-12-07T00:00:01Z",
        "task_pack_sha256":spec.pack["pack_sha256"],
        "records_artifact":{
            "filename":spec.name,
            "sha256":artifact_sha256,
            "record_count":record_count
        }
    });
    let manifest_path = spec.temp.join(format!("{}.manifest.json", spec.name));
    fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    manifest_path
}

pub fn make_artifact(
    spec: ArtifactSpec<'_>,
    mutate: impl FnOnce(&mut [Value]),
) -> (PathBuf, PathBuf, String) {
    let thread_id = format!("thread-synthetic-{}", spec.name);
    let mut envelopes: Vec<Value> = spec
        .task_indexes
        .iter()
        .map(|index| envelope(&thread_id, spec.pack, *index))
        .collect();
    mutate(&mut envelopes);
    let records_text = envelopes
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let records = spec.temp.join(spec.name);
    fs::write(&records, records_text.as_bytes()).unwrap();
    let artifact_sha256 = sha256_hex(records_text.as_bytes());
    let manifest_path =
        write_artifact_manifest(&spec, &thread_id, &artifact_sha256, envelopes.len());
    (records, manifest_path, artifact_sha256)
}

pub struct ProviderEvidenceSpec<'a> {
    pub model: &'a str,
    pub temp: &'a Path,
    pub artifact_sha256: &'a str,
    pub revision: Option<&'a str>,
    pub artifact_binding: Option<&'a str>,
    pub thread_id: String,
}

pub fn provider_spec<'a>(
    fixture: &'a ExportFixture,
    temp: &'a Path,
    artifact_sha256: &'a str,
    name: &'a str,
) -> ProviderEvidenceSpec<'a> {
    ProviderEvidenceSpec {
        model: fixture.pack["model_identity"].as_str().unwrap(),
        temp,
        artifact_sha256,
        revision: Some(REVISION),
        artifact_binding: None,
        thread_id: format!("thread-synthetic-{name}"),
    }
}

pub fn write_provider_evidence(spec: ProviderEvidenceSpec<'_>) -> PathBuf {
    let evidence = json!({
        "schema":"euthymia-hyperagent-provider-evidence-v1",
        "provider":"synthetic-independent-provider",
        "source":"synthetic test evidence — not real provider evidence",
        "captured_at":"2026-12-07T00:02:00Z",
        "model_identity":spec.model,
        "model_revision":spec.revision,
        "records_artifact_sha256":spec.artifact_binding.unwrap_or(spec.artifact_sha256),
        "thread_id":spec.thread_id,
        "run_id":"run-synthetic"
    });
    let path = spec.temp.join(format!(
        "provider-evidence-{}.json",
        &spec.artifact_sha256[..12]
    ));
    fs::write(&path, serde_json::to_vec_pretty(&evidence).unwrap()).unwrap();
    path
}

pub fn mutate_json_file(path: &Path, mutate: impl FnOnce(&mut Value)) {
    let mut value: Value =
        serde_json::from_str(&fs::read_to_string(path).expect("JSON reads")).expect("JSON parses");
    mutate(&mut value);
    fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

pub fn mutate_provider_evidence(path: &Path, mutate: impl FnOnce(&mut Value)) {
    mutate_json_file(path, mutate);
}

pub fn evidence_for_artifact(
    fixture: &ExportFixture,
    temp: &Path,
    name: &str,
    artifact_sha256: &str,
) -> PathBuf {
    write_provider_evidence(provider_spec(fixture, temp, artifact_sha256, name))
}

pub fn ingest_args(
    fixture: &ExportFixture,
    records: &Path,
    manifest: &Path,
    evidence: Option<&Path>,
) -> Vec<String> {
    let mut args = vec![
        "ingest-hyperagent".into(),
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

pub fn copy_dir_recursive(source: &Path, destination: &Path) {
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

pub struct ImportedArtifact {
    pub records: PathBuf,
    pub manifest: PathBuf,
    pub artifact_sha256: String,
    pub evidence: PathBuf,
}

pub fn import_artifact(
    fixture: &ExportFixture,
    temp: &Path,
    name: &str,
    task_indexes: &[usize],
) -> ImportedArtifact {
    let (records, manifest, artifact_sha256) = make_artifact(
        artifact_spec(temp, name, &fixture.pack, task_indexes),
        |_| {},
    );
    let evidence = evidence_for_artifact(fixture, temp, name, &artifact_sha256);
    assert_success(&run_generate(&ingest_args(
        fixture,
        &records,
        &manifest,
        Some(&evidence),
    )));
    ImportedArtifact {
        records,
        manifest,
        artifact_sha256,
        evidence,
    }
}

pub fn latest_checkpoint(dir: &Path) -> PathBuf {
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

pub fn write_standard_artifact(
    temp: &Path,
    fixture: &ExportFixture,
    name: &str,
    task_indexes: &[usize],
) -> (PathBuf, PathBuf, String, PathBuf) {
    let (records, manifest, artifact_sha256) = make_artifact(
        artifact_spec(temp, name, &fixture.pack, task_indexes),
        |_| {},
    );
    let evidence = evidence_for_artifact(fixture, temp, name, &artifact_sha256);
    (records, manifest, artifact_sha256, evidence)
}
