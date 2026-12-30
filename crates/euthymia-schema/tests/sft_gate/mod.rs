use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::json;

use super::{Fixture, sha};

mod frozen;

const VERIFIER: &str = env!("CARGO_BIN_EXE_euthymia-check-agoge-admission");
const CRATE: &str = env!("CARGO_MANIFEST_DIR");

fn python(f: &Fixture) -> Command {
    let default = if cfg!(windows) { "python" } else { "python3" };
    let mut command = Command::new(env::var_os("EUTHYMIA_AGOGE_PYTHON").unwrap_or(default.into()));
    command.current_dir(f.dir.path()).envs([
        ("HF_HUB_OFFLINE", "1"),
        ("HF_DATASETS_OFFLINE", "1"),
        ("HF_HUB_DISABLE_TELEMETRY", "1"),
        ("PYTHONIOENCODING", "utf-8"),
        ("CUDA_VISIBLE_DEVICES", "-1"),
    ]);
    command
        .env_remove("PYTHONOPTIMIZE")
        .env("HF_HOME", f.dir.path().join("hf-cache"))
        .arg("-B");
    command
}

fn with_verifier_path(cmd: &mut Command, verifier: &str) {
    let mut paths = vec![Path::new(verifier).parent().unwrap().to_path_buf()];
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    cmd.env("PATH", env::join_paths(paths).unwrap());
}

fn gate(f: &Fixture) -> Command {
    let script = PathBuf::from(CRATE).join("../../scripts/agoge_sft_gate.py");
    let mut cmd = python(f);
    cmd.arg(script)
        .args(["--config", "run.yaml", "--verifier", VERIFIER])
        .args(Fixture::handoff_args(&f.write_manifest()));
    cmd
}

fn reject_before_config(f: &Fixture, expected: &str) {
    // No Agoge installation or configuration is needed to reject this release.
    let script = Path::new(CRATE).join("../../scripts/agoge_train.py");
    for name in ["train-lora", "train-qlora"] {
        let mut command = python(f);
        with_verifier_path(&mut command, VERIFIER);
        let output = command
            .arg(&script)
            .args([
                name,
                "--config",
                "missing.yaml",
                "--split-manifest",
                "missing.json",
                "--split-manifest-sha256",
                &"a".repeat(64),
            ])
            .args(Fixture::handoff_args(&f.write_manifest()))
            .output()
            .unwrap();
        assert_rejected(output, expected);
    }
    assert_rejected(gate(f).output().unwrap(), expected);
}

fn assert_rejected(output: Output, expected: &str) {
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(error.contains(expected), "{error}");
    assert!(!error.contains("A fictional") && !error.contains("Traceback"));
}

#[test]
#[ignore = "requires a local Python interpreter"]
fn rejects_each_held_out_identity_before_opening_the_config() {
    for field in ["canonical_id", "content_sha256", "lineage_id", "group_id"] {
        let mut f = Fixture::new();
        f.partitions[1]["group_id"] = json!("fictional-group");
        let value = if field == "content_sha256" {
            json!(sha(json!({"text": f.partitions[1]["text"]})
                .to_string()
                .as_bytes()))
        } else {
            f.partitions[1][field].clone()
        };
        f.membership["members"][0][field] = value.clone();
        f.write_pinned_inputs();
        let membership = f.dir.path().join("membership.json");
        let before = fs::read(&membership).unwrap();
        reject_before_config(&f, &format!("shares {field} {value} with held-out"));
        assert_eq!(before, fs::read(membership).unwrap());
    }
}

#[test]
#[ignore = "requires a local Python interpreter"]
fn rejects_missing_benchmark_and_ineligible_sources_before_config() {
    let mut f = Fixture::new();
    f.write_pinned_inputs();
    fs::remove_file(f.dir.path().join("membership.json")).unwrap();
    reject_before_config(&f, "read benchmark membership");
    f.write_pinned_inputs();
    f.manifest["rights"]["private_conversations"] = json!(true);
    reject_before_config(&f, "excludes private conversations");
    f.manifest["rights"]["private_conversations"] = json!(false);
    f.admission["rows"]["eu-brk-001"]["verdict"] = json!("rejected");
    f.write_pinned_inputs();
    reject_before_config(&f, "no successful admission verdict");
    f.sources[0]["verification"] = json!(null);
    f.write_pinned_inputs();
    reject_before_config(&f, "SFT record is unverified");
    f.manifest
        .as_object_mut()
        .unwrap()
        .remove("benchmark_sha256");
    reject_before_config(&f, "invalid SFT handoff manifest");
}

fn success(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "requires a local Agoge Python environment with datasets"]
fn loads_real_agoge_config_and_partitions_without_initializing_a_trainer() {
    let mut f = Fixture::new();
    f.write_pinned_inputs();
    fs::write(
        f.dir.path().join("run.yaml"),
        "model_id: offline-fixture\ndataset_path: train.jsonl\n",
    )
    .unwrap();
    success(gate(&f).output().unwrap());
    let script = Path::new(CRATE).join("tests/sft_gate/consumer.py");
    let cache = tempfile::tempdir().unwrap();
    success(
        python(&f)
            .env("HF_DATASETS_CACHE", cache.path())
            .arg(script)
            .args([VERIFIER, &f.write_manifest()])
            .output()
            .unwrap(),
    );
    cache.close().expect("release the consumer Arrow cache");
}
