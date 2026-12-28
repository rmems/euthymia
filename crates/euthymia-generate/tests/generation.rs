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
        &fs::read_to_string(root.join("config/sft-generation.v2.json")).expect("config reads"),
    )
    .expect("config parses");
    adjust(&mut config);
    let path = temp.join("generation-config.json");
    fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).expect("config writes");
    path
}

fn plan_args(config: &Path, state: &Path) -> Vec<String> {
    vec![
        "plan".into(),
        "--config".into(),
        config.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
    ]
}

fn procedural_args(config: &Path, state: &Path, raw: &Path, batch: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "procedural".into(),
        "--config".into(),
        config.display().to_string(),
        "--state-dir".into(),
        state.display().to_string(),
        "--output-root".into(),
        raw.display().to_string(),
    ];
    if let Some(batch) = batch {
        args.extend(["--batch-id".into(), batch.into()]);
    }
    args
}

fn run_plan(root: &Path, config: &Path, state: &Path) {
    assert_success(&run_generate(root, &plan_args(config, state)));
}

struct ProceduralRun<'a> {
    root: &'a Path,
    config: &'a Path,
    state: &'a Path,
    raw: &'a Path,
    batch: Option<&'a str>,
}

fn run_procedural(run: ProceduralRun<'_>) -> Output {
    run_generate(
        run.root,
        &procedural_args(run.config, run.state, run.raw, run.batch),
    )
}

fn run_campaign(temp: &Path, config: &Path) -> String {
    let root = workspace_root();
    let state = temp.join("state");
    let raw = temp.join("raw");
    fs::create_dir(&raw).expect("raw root creates");
    run_plan(&root, config, &state);
    for index in 1..=10 {
        let batch = format!("batch-{index:06}");
        assert_success(&run_procedural(ProceduralRun {
            root: &root,
            config,
            state: &state,
            raw: &raw,
            batch: Some(&batch),
        }));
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

fn assert_schema_valid(jsonl: &str) {
    let validator = RecordValidator::new(RecordKind::Sft).unwrap();
    for line in jsonl.lines() {
        assert!(
            validator.validate_line(line).is_empty(),
            "row must validate: {:?}",
            validator.validate_line(line)
        );
    }
}

fn assert_unique_natural_rows(rows: &[SftRecordV2]) {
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
}

fn generation_config(config: &Path) -> euthymia_generate::GenerationConfig {
    serde_json::from_str(&fs::read_to_string(config).unwrap()).unwrap()
}

fn assert_quotas_and_axis_caps(rows: &[SftRecordV2], config: &Path) {
    let taxonomy =
        euthymia_generate::taxonomy::load_taxonomy(&generation_config(config), &workspace_root())
            .unwrap();
    euthymia_generate::procedural::validate_axis_caps(rows, &taxonomy).unwrap();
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
    }
    assert!(rows.iter().all(|row| {
        row.verification.as_ref().is_some_and(|verification| {
            verification.status == euthymia_schema::enums::VerificationStatus::Pending
        })
    }));
}

fn assert_campaign_diversity(rows: &[SftRecordV2], config: &Path) {
    let generation = generation_config(config);
    let taxonomy =
        euthymia_generate::taxonomy::load_taxonomy(&generation, &workspace_root()).unwrap();
    let plan = euthymia_generate::plan::build_plan(
        &taxonomy,
        generation.campaign.target_candidates,
        generation.campaign.batch_size,
        generation.seed,
    )
    .unwrap();
    let slots = plan
        .slots(0, generation.campaign.target_candidates)
        .unwrap();
    let report = euthymia_generate::procedural::diversity_report(rows, &slots, generation.seed);
    assert_eq!(report["row_count"], 250);
    assert_eq!(report["exact_prompts"]["unique"], 250);
    assert_eq!(report["prompt_template_combinations"]["unique"], 250);
    assert!(
        report["exact_responses"]["unique"].as_u64().unwrap() >= 245,
        "exact responses remain meaningfully unique: {report}"
    );
    assert!(
        report["response_template_combinations"]["unique"]
            .as_u64()
            .unwrap()
            >= 245,
        "response template combinations remain meaningfully diverse: {report}"
    );
    assert!(
        report["repeated_phrases"]["unique_long_clauses"]
            .as_u64()
            .unwrap()
            > 500,
        "long-clause inventory is much broader than the original templates: {report}"
    );
    assert!(
        report["repeated_phrases"]["max_repetition"]
            .as_u64()
            .unwrap()
            <= 75,
        "long-clause repetition stays well below the old hundred-row level: {report}"
    );
    assert!(
        report["limitations"]
            .as_str()
            .unwrap()
            .contains("not a substitute for teacher or human-authored variety")
    );
}

fn assert_pre_admission(temp: &Path, jsonl: &str) {
    let pooled = temp.join("pooled.jsonl");
    fs::write(&pooled, jsonl).unwrap();
    let scores = temp.join("empty-scores.jsonl");
    fs::write(&scores, "").unwrap();
    let outputs = admit_batch(
        &[pooled],
        &FileScorer::load(&scores).unwrap(),
        &AdmissionConfig {
            batch: "generated-smoke",
            output_root: temp,
            report_path: &temp.join("admission-report.json"),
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
    assert_schema_valid(&first_jsonl);
    let rows = parse_rows(&first_jsonl);
    assert_unique_natural_rows(&rows);
    assert_campaign_diversity(&rows, &config);
    assert_quotas_and_axis_caps(&rows, &config);
    assert_pre_admission(first.path(), &first_jsonl);
}

fn prepare_interrupted_campaign(temp: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let root = workspace_root();
    let config = write_config(temp, |_| {});
    let state = temp.join("state");
    let raw = temp.join("raw");
    fs::create_dir(&raw).unwrap();
    run_plan(&root, &config, &state);
    for batch in ["batch-000001", "batch-000002"] {
        assert_success(&run_procedural(ProceduralRun {
            root: &root,
            config: &config,
            state: &state,
            raw: &raw,
            batch: Some(batch),
        }));
    }
    (config, state, raw)
}

fn assert_committed_batch_rejected(config: &Path, state: &Path, raw: &Path, first_bytes: &[u8]) {
    let root = workspace_root();
    let repeat = run_procedural(ProceduralRun {
        root: &root,
        config,
        state,
        raw,
        batch: Some("batch-000001"),
    });
    assert!(!repeat.status.success());
    assert!(String::from_utf8_lossy(&repeat.stderr).contains("already committed"));
    assert_eq!(
        fs::read(raw.join("batch-000001-procedural/candidates.jsonl")).unwrap(),
        first_bytes
    );
}

fn assert_changed_config_rejected(temp: &Path, state: &Path) {
    let root = workspace_root();
    let changed = write_config(temp, |config| config["seed"] = 43.into());
    let incompatible = run_generate(&root, &plan_args(&changed, state));
    assert!(!incompatible.status.success());
    assert!(String::from_utf8_lossy(&incompatible.stderr).contains("configuration changed"));
}

#[test]
fn interrupted_campaign_resumes_without_rewriting_completed_batch() {
    let temp = tempfile::tempdir().unwrap();
    let root = workspace_root();
    let (config, state, raw) = prepare_interrupted_campaign(temp.path());
    let first_bytes = fs::read(raw.join("batch-000001-procedural/candidates.jsonl")).unwrap();
    assert_committed_batch_rejected(&config, &state, &raw, &first_bytes);
    assert_success(&run_procedural(ProceduralRun {
        root: &root,
        config: &config,
        state: &state,
        raw: &raw,
        batch: None,
    }));
    assert!(
        raw.join("batch-000003-procedural/candidates.jsonl")
            .exists()
    );
    assert_changed_config_rejected(temp.path(), &state);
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

fn produce_source_batch(temp: &Path, config: &Path) {
    let root = workspace_root();
    let state = temp.join("source-state");
    let raw = temp.join("source-raw");
    fs::create_dir(&raw).unwrap();
    run_plan(&root, config, &state);
    assert_success(&run_procedural(ProceduralRun {
        root: &root,
        config,
        state: &state,
        raw: &raw,
        batch: Some("batch-000001"),
    }));
}

fn prepare_recovery(temp: &Path, config: &Path) -> (PathBuf, PathBuf) {
    let state = temp.join("recovery-state");
    let raw = temp.join("recovery-raw");
    fs::create_dir(&raw).unwrap();
    run_plan(&workspace_root(), config, &state);
    copy_dir_recursive(
        &temp.join("source-raw/batch-000001-procedural"),
        &raw.join("batch-000001-procedural"),
    );
    (state, raw)
}

#[test]
fn completed_uncommitted_procedural_output_is_adopted_on_resume() {
    let temp = tempfile::tempdir().unwrap();
    let root = workspace_root();
    let config = write_config(temp.path(), |_| {});
    produce_source_batch(temp.path(), &config);
    let (state, raw) = prepare_recovery(temp.path(), &config);
    assert_success(&run_procedural(ProceduralRun {
        root: &root,
        config: &config,
        state: &state,
        raw: &raw,
        batch: Some("batch-000001"),
    }));
    let report = run_generate(
        &root,
        &[
            "report".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            state.display().to_string(),
        ],
    );
    assert_success(&report);
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(report["telemetry"]["procedural_written"], 25);
}

#[test]
fn concurrent_procedural_processes_are_serialized_without_checkpoint_loss() {
    let temp = tempfile::tempdir().unwrap();
    let root_path = workspace_root();
    let root = root_path.as_path();
    let config = write_config(temp.path(), |_| {});
    let state = temp.path().join("state");
    let raw = temp.path().join("raw");
    fs::create_dir(&raw).unwrap();
    run_plan(root, &config, &state);

    let outputs = std::thread::scope(|scope| {
        let handles: Vec<_> = (1..=3)
            .map(|index| {
                let batch = format!("batch-{index:06}");
                let args = procedural_args(&config, &state, &raw, Some(&batch));
                scope.spawn(move || run_generate(root, &args))
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("procedural thread joins"))
            .collect::<Vec<_>>()
    });
    for output in &outputs {
        assert_success(output);
    }

    let report = run_generate(
        root,
        &[
            "report".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            state.display().to_string(),
        ],
    );
    assert_success(&report);
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(report["telemetry"]["attempted"], 75);
    assert_eq!(report["telemetry"]["procedural_written"], 75);
}

#[test]
fn prospective_contract_cannot_back_a_v1_campaign() {
    let temp = tempfile::tempdir().unwrap();
    let config = write_config(temp.path(), |config| {
        config["contract_path"] = "contract/BEHAVIORAL_CONTRACT.md".into();
    });
    for args in [
        vec![
            "check-config".into(),
            "--config".into(),
            config.display().to_string(),
        ],
        plan_args(&config, &temp.path().join("state")),
    ] {
        let output = run_generate(&workspace_root(), &args);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("exact V0.1.0 contract"));
    }
}
