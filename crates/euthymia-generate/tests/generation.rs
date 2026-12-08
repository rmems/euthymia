use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use euthymia_schema::records::SftRecordV2;
use euthymia_schema::validator::{RecordKind, RecordValidator};
use euthymia_verify::{AdmissionConfig, FileScorer, admit_batch};
use serde_json::Value;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn run_generate(root: &Path, args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_euthymia-generate"))
        .args(args)
        .current_dir(root)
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

fn write_config(temp: &Path, adjust: impl FnOnce(&mut Value)) -> PathBuf {
    let root = workspace_root();
    let mut config: Value = serde_json::from_str(
        &fs::read_to_string(root.join("config/sft-generation.v1.json")).expect("config reads"),
    )
    .expect("config parses");
    adjust(&mut config);
    let path = temp.join("generation-config.json");
    fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).expect("config writes");
    path
}

fn run_campaign(temp: &Path, config: &Path) -> String {
    let root = workspace_root();
    let state = temp.join("state");
    let raw = temp.join("raw");
    fs::create_dir(&raw).expect("raw root creates");
    assert_success(&run_generate(
        &root,
        &[
            "plan".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            state.display().to_string(),
        ],
    ));
    for index in 1..=10 {
        assert_success(&run_generate(
            &root,
            &[
                "procedural".into(),
                "--config".into(),
                config.display().to_string(),
                "--state-dir".into(),
                state.display().to_string(),
                "--output-root".into(),
                raw.display().to_string(),
                "--batch-id".into(),
                format!("batch-{index:06}"),
            ],
        ));
    }
    let mut all = String::new();
    for index in 1..=10 {
        all.push_str(
            &fs::read_to_string(raw.join(format!("batch-{index:06}-procedural/candidates.jsonl")))
                .expect("batch candidates read"),
        );
    }
    all
}

fn parse_rows(jsonl: &str) -> Vec<SftRecordV2> {
    jsonl
        .lines()
        .map(|line| serde_json::from_str(line).expect("v2 row parses"))
        .collect()
}

#[test]
fn procedural_campaign_is_reproducible_schema_valid_and_pre_admission() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let config = write_config(first.path(), |_| {});
    let first_jsonl = run_campaign(first.path(), &config);
    let second_jsonl = run_campaign(second.path(), &config);
    assert_eq!(
        first_jsonl, second_jsonl,
        "same config reproduces exact bytes"
    );
    assert_eq!(first_jsonl.lines().count(), 250);

    let validator = RecordValidator::new(RecordKind::Sft).unwrap();
    for line in first_jsonl.lines() {
        assert!(
            validator.validate_line(line).is_empty(),
            "row must validate: {:?}",
            validator.validate_line(line)
        );
    }
    let rows = parse_rows(&first_jsonl);
    let mut lineage_ids = std::collections::BTreeSet::new();
    assert!(
        rows.iter()
            .all(|row| lineage_ids.insert(row.lineage_id.as_str())),
        "lineage IDs must be unique per generated slot"
    );
    let mut user_messages = std::collections::BTreeSet::new();
    assert!(
        rows.iter()
            .all(|row| user_messages.insert(row.user_message.as_str())),
        "natural prompt variation must keep user messages unique per generated slot"
    );
    assert!(
        rows.iter()
            .all(|row| !row.user_message.contains("recurrence number")),
        "synthetic uniqueness metadata must not leak mechanically into the prompt"
    );
    euthymia_generate::procedural::validate_axis_caps(
        &rows,
        &euthymia_generate::taxonomy::load_taxonomy(
            &serde_json::from_value(
                serde_json::from_str(&fs::read_to_string(&config).unwrap()).unwrap(),
            )
            .unwrap(),
            &workspace_root(),
        )
        .unwrap(),
    )
    .unwrap();
    for cell in euthymia_generate::taxonomy::parse_coverage(
        &fs::read(workspace_root().join("taxonomy/coverage-matrix.csv")).unwrap(),
    )
    .unwrap()
    {
        let count = rows
            .iter()
            .filter(|row| row.family == cell.family && row.primary_competency == cell.primary)
            .count();
        assert_eq!(count, cell.quota, "taxonomy quota met");
        assert!(rows.iter().all(|row| {
            row.verification.as_ref().is_some_and(|verification| {
                verification.status == euthymia_schema::enums::VerificationStatus::Pending
            })
        }));
    }

    let pooled = first.path().join("pooled.jsonl");
    fs::write(&pooled, &first_jsonl).unwrap();
    let scores = first.path().join("empty-scores.jsonl");
    fs::write(&scores, "").unwrap();
    let outputs = admit_batch(
        &[pooled],
        &FileScorer::load(&scores).unwrap(),
        &AdmissionConfig {
            batch: "generated-smoke",
            output_root: first.path(),
            report_path: &first.path().join("admission-report.json"),
            import_manifest: None,
        },
    )
    .unwrap();
    assert!(
        fs::read_to_string(outputs.admitted)
            .unwrap()
            .trim()
            .is_empty()
    );
    assert_eq!(
        fs::read_to_string(outputs.rejected)
            .unwrap()
            .lines()
            .count(),
        250,
        "raw generated rows are rejected before independent admission"
    );
}

#[test]
fn interrupted_campaign_resumes_without_rewriting_completed_batch() {
    let temp = tempfile::tempdir().unwrap();
    let root = workspace_root();
    let config = write_config(temp.path(), |_| {});
    let state = temp.path().join("state");
    let raw = temp.path().join("raw");
    fs::create_dir(&raw).unwrap();
    assert_success(&run_generate(
        &root,
        &[
            "plan".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            state.display().to_string(),
        ],
    ));
    for batch in ["batch-000001", "batch-000002"] {
        assert_success(&run_generate(
            &root,
            &[
                "procedural".into(),
                "--config".into(),
                config.display().to_string(),
                "--state-dir".into(),
                state.display().to_string(),
                "--output-root".into(),
                raw.display().to_string(),
                "--batch-id".into(),
                batch.into(),
            ],
        ));
    }
    let first_bytes = fs::read(raw.join("batch-000001-procedural/candidates.jsonl")).unwrap();
    let repeat = run_generate(
        &root,
        &[
            "procedural".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            state.display().to_string(),
            "--output-root".into(),
            raw.display().to_string(),
            "--batch-id".into(),
            "batch-000001".into(),
        ],
    );
    assert!(!repeat.status.success());
    assert!(String::from_utf8_lossy(&repeat.stderr).contains("already committed"));
    assert_eq!(
        fs::read(raw.join("batch-000001-procedural/candidates.jsonl")).unwrap(),
        first_bytes
    );

    assert_success(&run_generate(
        &root,
        &[
            "procedural".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            state.display().to_string(),
            "--output-root".into(),
            raw.display().to_string(),
        ],
    ));
    assert!(
        raw.join("batch-000003-procedural/candidates.jsonl")
            .exists()
    );

    let changed = write_config(temp.path(), |config| config["seed"] = 43.into());
    let incompatible = run_generate(
        &root,
        &[
            "plan".into(),
            "--config".into(),
            changed.display().to_string(),
            "--state-dir".into(),
            state.display().to_string(),
        ],
    );
    assert!(!incompatible.status.success());
    assert!(String::from_utf8_lossy(&incompatible.stderr).contains("configuration changed"));
}

#[test]
fn different_seed_changes_content_but_not_quota_shape() {
    let temp_a = tempfile::tempdir().unwrap();
    let temp_b = tempfile::tempdir().unwrap();
    let config_a = write_config(temp_a.path(), |_| {});
    let config_b = write_config(temp_b.path(), |config| config["seed"] = 43.into());
    let first = run_campaign(temp_a.path(), &config_a);
    let second = run_campaign(temp_b.path(), &config_b);
    assert_ne!(first, second);
    assert_eq!(first.lines().count(), second.lines().count());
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
fn completed_uncommitted_procedural_output_is_adopted_on_resume() {
    let temp = tempfile::tempdir().unwrap();
    let root = workspace_root();
    let config = write_config(temp.path(), |_| {});
    let source_state = temp.path().join("source-state");
    let source_raw = temp.path().join("source-raw");
    fs::create_dir(&source_raw).unwrap();
    assert_success(&run_generate(
        &root,
        &[
            "plan".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            source_state.display().to_string(),
        ],
    ));
    assert_success(&run_generate(
        &root,
        &[
            "procedural".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            source_state.display().to_string(),
            "--output-root".into(),
            source_raw.display().to_string(),
            "--batch-id".into(),
            "batch-000001".into(),
        ],
    ));

    let recovery_state = temp.path().join("recovery-state");
    let recovery_raw = temp.path().join("recovery-raw");
    fs::create_dir(&recovery_raw).unwrap();
    assert_success(&run_generate(
        &root,
        &[
            "plan".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            recovery_state.display().to_string(),
        ],
    ));
    copy_dir_recursive(
        &source_raw.join("batch-000001-procedural"),
        &recovery_raw.join("batch-000001-procedural"),
    );
    assert_success(&run_generate(
        &root,
        &[
            "procedural".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            recovery_state.display().to_string(),
            "--output-root".into(),
            recovery_raw.display().to_string(),
            "--batch-id".into(),
            "batch-000001".into(),
        ],
    ));
    let report = run_generate(
        &root,
        &[
            "report".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            recovery_state.display().to_string(),
        ],
    );
    assert_success(&report);
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(report["telemetry"]["procedural_written"], 25);
}
