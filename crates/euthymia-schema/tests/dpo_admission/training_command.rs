use std::{env, path::Path, process::Command};

use serde_json::json;

use super::{BIN, Fixture, fs, sha};

fn reject(f: &Fixture, expected: &str) {
    let args = f.command();
    let mut paths = vec![Path::new(BIN).parent().unwrap().to_path_buf()];
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let executable = env::var_os("EUTHYMIA_AGOGE_PYTHON")
        .unwrap_or_else(|| if cfg!(windows) { "python" } else { "python3" }.into());
    let output = Command::new(executable)
        .current_dir(f.dir.path())
        .env("PATH", env::join_paths(paths).unwrap())
        .arg("-B")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/agoge_train.py"))
        .args(["train-dpo", "--config", "missing.yaml"])
        .args(args.get_args())
        .output()
        .unwrap();
    let err = String::from_utf8(output.stderr).unwrap();
    assert!(
        !output.status.success() && output.stdout.is_empty(),
        "{err}"
    );
    assert!(err.contains(expected), "{err}");
    assert!(
        !err.contains("Fictional") && !err.contains("Traceback"),
        "{err}"
    );
}

#[test]
fn refuses_clean_dpo_and_never_dispatches_pairs_to_sft() {
    let mut f = Fixture::new();
    f.stage();
    let path = f.dir.path().join("membership.json");
    let before = fs::read(&path).unwrap();
    reject(&f, "Agoge has no pair-aware DPO training command");
    assert_eq!(before, fs::read(path).unwrap());
}

#[test]
fn verifies_both_completions_and_rights_before_reporting_backend_availability() {
    let mut f = Fixture::new();
    for field in ["chosen", "rejected"] {
        let text = format!(
            "User: {}\nAssistant: {}",
            f.splits[0][0]["prompt"].as_str().unwrap(),
            f.splits[0][0][field].as_str().unwrap()
        );
        f.membership["members"][0]["content_sha256"] =
            json!(sha(json!({"text":text}).to_string().as_bytes()));
        f.stage();
        reject(&f, "content_sha256");
    }
    f.manifest["rights"]["private_conversations"] = json!(true);
    reject(&f, "excludes private conversations");
}
