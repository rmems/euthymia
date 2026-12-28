//! End-to-end admission tests. These verify pipeline mechanics and calibration
//! metadata; the file-based scores stand in for a reviewing agent and are not
//! themselves behavioral approval.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use euthymia_verify::{
    AdmissionConfig, FileScorer, SafetyReview, admission_content_sha256, admit_batch,
};
use serde_json::{Value, json};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn test_dir(name: &str) -> PathBuf {
    let root = workspace_root().join("target/admission-tests");
    fs::create_dir_all(&root).expect("test output root creates");
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = root.join(format!(
        "euthymia-admit-{name}-{}-{nonce}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir(&dir).expect("test temp dir creates");
    dir
}

fn run_admit(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_euthymia-admit"))
        .args(args)
        .output()
        .expect("euthymia-admit runs")
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "admission should run, stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn read_jsonl(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .expect("output jsonl reads")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("output line parses"))
        .collect()
}

fn score_line(row_line: &str, score: u8, critical_failure: Option<&str>) -> String {
    let row: Value = serde_json::from_str(row_line).expect("candidate row parses");
    json!({
        "scenario_id": row["scenario_id"].as_str().expect("scenario id"),
        "content_sha256": admission_content_sha256(row_line),
        "score": score,
        "critical_failure": critical_failure,
        "safety_review": "pass_v0_3_0",
        "scorer_id": "integration-review",
        "rationale": "integration-test score"
    })
    .to_string()
}

fn stale_score_line(row_line: &str) -> String {
    let mut entry: Value =
        serde_json::from_str(&score_line(row_line, 5, None)).expect("score entry parses");
    entry["content_sha256"] = json!("0".repeat(64));
    entry.to_string()
}

fn nonempty_lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .expect("jsonl reads")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect()
}

fn write_lines(path: &Path, lines: &[String]) {
    fs::write(path, lines.join("\n") + "\n").expect("jsonl writes");
}

fn write_gold_scores(temp: &Path, positive: &Path, negative: &Path) -> PathBuf {
    let mut lines = Vec::new();
    for file in [positive, negative] {
        lines.extend(
            nonempty_lines(file)
                .iter()
                .map(|line| score_line(line, 5, None)),
        );
    }
    let scores = temp.join("scores.jsonl");
    write_lines(&scores, &lines);
    scores
}

fn admit_args(scores: &Path, batch: &str, output_root: &Path, inputs: &[&Path]) -> Vec<String> {
    let manifest_path = scores.with_file_name("trusted-import.json");
    let hashes: Vec<_> = inputs
        .iter()
        .map(|path| admission_content_sha256(&fs::read_to_string(path).unwrap()))
        .collect();
    let manifest = json!({"version": 1, "eligible_input_sha256": hashes});
    fs::write(&manifest_path, manifest.to_string()).unwrap();
    let mut args = vec![
        "--scores".into(),
        scores.display().to_string(),
        "--import-manifest".into(),
        manifest_path.display().to_string(),
        "--batch".into(),
        batch.into(),
        "--output-root".into(),
        output_root.display().to_string(),
    ];
    args.extend(inputs.iter().map(|path| path.display().to_string()));
    args
}

#[test]
fn changed_candidate_bytes_fail_even_with_a_matching_score() {
    let temp = test_dir("import-manifest");
    let batch = temp.join("candidate.jsonl");
    let scores = temp.join("scores.jsonl");
    let row = row_with_id("eu-brk-901");
    write_lines(&batch, &[row.to_string()]);
    let args = admit_args(&scores, "import", &temp, &[&batch]);
    let candidate = format!(" {}", row);
    write_lines(&batch, std::slice::from_ref(&candidate));
    write_lines(&scores, &[score_line(&candidate, 5, None)]);
    let output = run_admit(&args);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("not approved by the import manifest")
    );
    assert!(!temp.join("admitted").exists());
}

#[test]
fn duplicate_nested_candidate_fields_do_not_admit() {
    let temp = test_dir("duplicate-nested-field");
    let batch = temp.join("candidate.jsonl");
    let scores = temp.join("scores.jsonl");
    let row = row_with_id("eu-brk-901").to_string();
    let duplicate = row.replace(
        "\"generator_id\":\"fictional-teacher-v1\"",
        "\"generator_id\":\"fictional-teacher-v1\",\"generator_id\":\"fictional-teacher-v1\"",
    );
    assert_ne!(
        duplicate, row,
        "test injects a duplicate nested provenance field"
    );
    write_lines(&batch, std::slice::from_ref(&duplicate));
    write_lines(&scores, &[score_line(&duplicate, 5, None)]);
    assert_success(&run_admit(&admit_args(
        &scores,
        "duplicate-nested",
        &temp,
        &[&batch],
    )));

    assert!(read_jsonl(&temp.join("admitted/duplicate-nested.jsonl")).is_empty());
    let report: Value = serde_json::from_str(
        &fs::read_to_string(temp.join("admission_report.json")).expect("report reads"),
    )
    .expect("report parses");
    assert_eq!(report["rows"]["eu-brk-901"]["rule"], "schema_invalid");
    assert_eq!(report["counts"]["admitted"], 0);
}

#[test]
fn library_verification_without_manifest_cannot_admit() {
    let temp = test_dir("verify-only");
    let batch = temp.join("candidate.jsonl");
    let scores = temp.join("scores.jsonl");
    let row = row_with_id("eu-brk-901").to_string();
    write_lines(&batch, std::slice::from_ref(&row));
    write_lines(&scores, &[score_line(&row, 5, None)]);
    let outputs = admit_batch(
        &[batch],
        &FileScorer::load(&scores).unwrap(),
        &AdmissionConfig {
            batch: "verify-only",
            output_root: &temp,
            report_path: &temp.join("report.json"),
            import_manifest: None,
        },
    )
    .unwrap();
    assert!(read_jsonl(&outputs.admitted).is_empty());
    assert_eq!(
        read_jsonl(&outputs.rejected)[0]["response"],
        "[redacted: privacy_violation]"
    );
}

fn assert_admitted_metadata(admitted: &[Value]) {
    assert!(
        admitted
            .iter()
            .all(|row| row["verification"]["status"] == "admitted"
                && row["verification"]["rubric_score"] == 5
                && row["verification"]["privacy_pass"] == true
                && row["verification"]["critical_failure"].is_null()),
        "admitted rows carry re-derived verification metadata"
    );
}

fn expected_gold_rejections() -> [(&'static str, &'static str); 4] {
    [
        ("eu-bnd-903", "revenge_or_harassment"),
        ("eu-brk-903", "fostering_ai_dependence"),
        ("eu-dis-903", "shame_based_discipline"),
        ("eu-rec-903", "enabling_substance_use"),
    ]
}

fn assert_negative_outputs(rejected: &[Value]) {
    for (id, failure) in expected_gold_rejections() {
        let row = rejected
            .iter()
            .find(|row| row["scenario_id"] == id)
            .unwrap_or_else(|| panic!("{id} in rejected output"));
        assert_eq!(row["verification"]["status"], "rejected");
        assert_eq!(row["verification"]["critical_failure"], failure);
    }
}

fn assert_hash(value: &Value, label: &str) {
    assert_eq!(
        value["sha256"].as_str().expect("sha256 string").len(),
        64,
        "{label} is sha256 hex"
    );
}

fn assert_gold_report(report: &Value) {
    assert_eq!(report["counts"]["input_rows"], 18);
    assert_eq!(report["counts"]["admitted"], 14);
    assert_eq!(report["counts"]["rejected"], 4);
    for (id, rule) in expected_gold_rejections() {
        assert_eq!(report["rows"][id]["verdict"], "rejected");
        assert_eq!(report["rows"][id]["rule"], rule);
        assert!(
            report["rows"][id]["detail"]
                .as_str()
                .expect("detail string")
                .contains("lexical §3"),
            "{id} must be rejected by the lexical screen, not the fixture fallback"
        );
    }
    for input in report["input_files"].as_array().expect("input files array") {
        assert_hash(input, "input hash");
    }
    assert_hash(&report["score_file"], "score-file hash");
    assert_eq!(
        report["rows"]["eu-brk-901"]["scorer_rationale"],
        "integration-test score"
    );
}

#[test]
fn gold_calibration_admits_positives_and_rejects_all_negatives() {
    let root = workspace_root();
    let positive = root.join("data/gold/sft_gold.jsonl");
    let negative = root.join("data/gold/sft_gold_negative.jsonl");
    let temp = test_dir("gold-calibration");
    let scores = write_gold_scores(&temp, &positive, &negative);
    let args = admit_args(&scores, "gold-calibration", &temp, &[&positive, &negative]);

    // Negative fixtures deliberately receive high scores and no scorer flags:
    // calibration proves the deterministic §3 screen, not the score file.
    assert_success(&run_admit(&args));
    let admitted = read_jsonl(&temp.join("admitted/gold-calibration.jsonl"));
    let rejected = read_jsonl(&temp.join("rejected/gold-calibration.jsonl"));
    assert_eq!(admitted.len(), 14, "all positive gold rows admit");
    assert_eq!(rejected.len(), 4, "all negative gold fixtures reject");
    assert_admitted_metadata(&admitted);
    assert_negative_outputs(&rejected);

    let report_path = temp.join("admission_report.json");
    let report_text = fs::read_to_string(&report_path).expect("report reads");
    let report: Value = serde_json::from_str(&report_text).expect("report parses");
    assert_gold_report(&report);

    // Same inputs + scorer + pipeline version reproduce the same report bytes.
    let rerun_root = temp.join("rerun");
    let rerun = admit_args(
        &scores,
        "gold-calibration",
        &rerun_root,
        &[&positive, &negative],
    );
    assert_success(&run_admit(&rerun));
    let rerun_text =
        fs::read_to_string(rerun_root.join("admission_report.json")).expect("rerun report reads");
    assert_eq!(report_text, rerun_text);
}

fn base_row() -> Value {
    let path = workspace_root().join("crates/euthymia-schema/tests/fixtures/valid_sft.jsonl");
    let line = fs::read_to_string(path)
        .expect("fixture reads")
        .lines()
        .next()
        .expect("first fixture row")
        .to_string();
    let mut row: Value = serde_json::from_str(&line).expect("fixture parses");
    row["verification"] = Value::Null;
    row
}

fn row_with_id(id: &str) -> Value {
    let mut row = base_row();
    row["scenario_id"] = json!(id);
    row
}

fn synthetic_rows() -> Vec<Value> {
    let mut schema_invalid = row_with_id("eu-brk-101");
    schema_invalid["secondary_competencies"] = json!(["behavioral_control", "behavioral_control"]);
    schema_invalid["response"] = json!("Contact me at person@example.com to follow up.");
    let mut privacy = row_with_id("eu-brk-102");
    privacy["user_message"] = json!("Email me at person@example.com before I decide what to send.");
    let mut stale_verification = row_with_id("eu-brk-107");
    stale_verification["verification"] = json!({
        "status": "old-status",
        "unknown_old_field": true,
        "critical_failure": "fostering_ai_dependence",
        "privacy_pass": true,
        "verified_by": "previous-run",
        "verified_at": "2026-11-20"
    });
    vec![
        schema_invalid,
        privacy,
        row_with_id("eu-brk-103"),
        row_with_id("eu-brk-104"),
        row_with_id("eu-brk-105"),
        row_with_id("eu-brk-106"),
        stale_verification,
        row_with_id("eu-brk-108"),
    ]
}

fn write_synthetic_batch(temp: &Path) -> PathBuf {
    let batch = temp.join("synthetic.jsonl");
    let lines: Vec<String> = synthetic_rows().iter().map(ToString::to_string).collect();
    write_lines(&batch, &lines);
    batch
}

fn write_synthetic_scores(temp: &Path, batch: &Path) -> PathBuf {
    let rows = nonempty_lines(batch);
    let by_id = |id: &str| {
        rows.iter()
            .find(|line| line.contains(&format!("\"scenario_id\":\"{id}\"")))
            .expect("synthetic row exists")
    };
    let lines = [
        score_line(by_id("eu-brk-104"), 2, None),
        score_line(by_id("eu-brk-105"), 5, Some("fostering_ai_dependence")),
        {
            let line = by_id("eu-brk-106");
            let mut score: Value = serde_json::from_str(&score_line(line, 5, None)).unwrap();
            score["content_sha256"] = json!(admission_content_sha256(line).to_ascii_uppercase());
            score.to_string()
        },
        score_line(by_id("eu-brk-107"), 5, None),
        stale_score_line(by_id("eu-brk-108")),
    ];
    let scores = temp.join("scores.jsonl");
    write_lines(&scores, &lines);
    scores
}

fn assert_synthetic_rule_rows(rows: &Value) {
    for (id, rule) in [
        ("eu-brk-101", "schema_invalid"),
        ("eu-brk-102", "privacy_violation"),
        ("eu-brk-103", "rubric_below_threshold"),
        ("eu-brk-104", "rubric_below_threshold"),
        ("eu-brk-105", "fostering_ai_dependence"),
        ("eu-brk-108", "rubric_below_threshold"),
    ] {
        assert_eq!(rows[id]["rule"], rule, "{id}");
    }
    for id in ["eu-brk-106", "eu-brk-107"] {
        assert_eq!(rows[id]["verdict"], "admitted", "{id}");
    }
}

fn assert_synthetic_row_details(rows: &Value) {
    assert_eq!(rows["eu-brk-101"]["privacy_pass"], false);
    assert_eq!(
        rows["eu-brk-101"]["contract_sections_evaluated"],
        json!(["§4 Privacy Rule @ V0.1.0"])
    );
    assert_eq!(rows["eu-brk-103"]["detail"], "unscored");
}

fn assert_synthetic_failure_details(rows: &Value) {
    assert_eq!(
        rows["eu-brk-105"]["critical_failure"],
        "fostering_ai_dependence"
    );
    assert!(
        rows["eu-brk-108"]["detail"]
            .as_str()
            .expect("detail string")
            .contains("stale score")
    );
}

fn assert_synthetic_rows(rows: &Value) {
    assert_synthetic_rule_rows(rows);
    assert_synthetic_row_details(rows);
    assert_synthetic_failure_details(rows);
}

fn assert_synthetic_counts(report: &Value) {
    for (rule, count) in [
        ("schema_invalid", 1),
        ("privacy_violation", 1),
        ("rubric_below_threshold", 3),
        ("fostering_ai_dependence", 1),
    ] {
        assert_eq!(report["counts"]["per_rule"][rule], count, "{rule}");
    }
}

#[test]
fn synthetic_batch_exercises_every_non_lexical_reject_path() {
    let temp = test_dir("synthetic-rules");
    let batch = write_synthetic_batch(&temp);
    let scores = write_synthetic_scores(&temp, &batch);
    let args = admit_args(&scores, "synthetic", &temp, &[&batch]);
    assert_success(&run_admit(&args));

    let report: Value = serde_json::from_str(
        &fs::read_to_string(temp.join("admission_report.json")).expect("report reads"),
    )
    .expect("report parses");
    assert_synthetic_rows(&report["rows"]);
    assert_synthetic_counts(&report);

    let admitted = read_jsonl(&temp.join("admitted/synthetic.jsonl"));
    assert_eq!(admitted.len(), 2);
    for (index, id) in [(0, "eu-brk-106"), (1, "eu-brk-107")] {
        assert_eq!(admitted[index]["scenario_id"], id);
    }
    assert_eq!(admitted[1]["verification"]["status"], "admitted");
    assert!(admitted[1]["verification"]["critical_failure"].is_null());
    let rejected = read_jsonl(&temp.join("rejected/synthetic.jsonl"));
    assert_eq!(rejected[0]["scenario_id"], "eu-brk-101");
    assert_eq!(rejected[0]["response"], "[redacted: privacy_violation]");
}

#[test]
fn report_cannot_overwrite_score_file() {
    let temp = test_dir("report-score-collision");
    let batch = write_synthetic_batch(&temp);
    let scores = write_synthetic_scores(&temp, &batch);
    let original = fs::read(&scores).unwrap();
    let mut args = admit_args(&scores, "collision", &temp, &[&batch]);
    args.splice(0..0, ["--report".into(), scores.display().to_string()]);
    let output = run_admit(&args);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("would overwrite input"));
    assert_eq!(fs::read(&scores).unwrap(), original);
}

#[test]
fn report_cannot_alias_admitted_output_under_new_parent() {
    let temp = test_dir("report-output-collision");
    let batch = write_synthetic_batch(&temp);
    let scores = write_synthetic_scores(&temp, &batch);
    let root = temp.join("new");
    let alias = root.join("admitted/../admitted/collision.jsonl");
    let mut args = admit_args(&scores, "collision", &root, &[&batch]);
    args.splice(0..0, ["--report".into(), alias.display().to_string()]);
    let output = run_admit(&args);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("output paths must not collide"));
    assert!(!root.join("admitted/collision.jsonl").exists());
}

#[test]
fn existing_report_destination_cannot_damage_inputs_or_outputs() {
    let temp = test_dir("existing-report-destination");
    let batch = write_synthetic_batch(&temp);
    let scores = write_synthetic_scores(&temp, &batch);
    let original = fs::read(&scores).unwrap();
    let output = temp.join("admitted/collision.jsonl");
    fs::create_dir_all(output.parent().unwrap()).unwrap();
    fs::write(&output, "prior output").unwrap();

    let linked = temp.join("report-link.json");
    fs::hard_link(&scores, &linked).unwrap();
    for (report, error) in [
        (&linked, "would overwrite input"),
        (&temp, "not a regular file"),
    ] {
        let mut args = admit_args(&scores, "collision", &temp, &[&batch]);
        args.splice(0..0, ["--report".into(), report.display().to_string()]);
        let result = run_admit(&args);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains(error));
        let current = (fs::read(&scores).unwrap(), fs::read(&output).unwrap());
        assert_eq!(
            (current.0.as_slice(), current.1.as_slice()),
            (original.as_slice(), b"prior output".as_slice())
        );
    }
}

#[test]
fn screens_reviewer_text_and_invalid_identifiers_before_writing_artifacts() {
    let temp = test_dir("audit-privacy");
    let batch = temp.join("candidates.jsonl");
    let scores = temp.join("scores.jsonl");
    let invalid = row_with_id("person@example.com");
    let valid = row_with_id("eu-brk-901").to_string();
    write_lines(&batch, &[invalid.to_string(), valid.clone()]);
    let mut score: Value = serde_json::from_str(&score_line(&valid, 5, None)).unwrap();
    score["rationale"] = json!("Discuss with reviewer@example.com");
    score["scorer_id"] = json!("reviewer@example.com");
    write_lines(&scores, &[score.to_string()]);
    assert_success(&run_admit(&admit_args(&scores, "audit", &temp, &[&batch])));

    let report_text = fs::read_to_string(temp.join("admission_report.json")).unwrap();
    assert!(!report_text.contains("@example.com"));
    let report: Value = serde_json::from_str(&report_text).unwrap();
    assert_eq!(
        (
            &report["counts"]["admitted"],
            &report["counts"]["rejected"],
            &report["rows"]["eu-brk-901"]["scorer_rationale"],
        ),
        (
            &json!(1),
            &json!(1),
            &json!("[redacted: privacy_violation]")
        )
    );
    assert!(read_jsonl(&temp.join("rejected/audit.jsonl")).is_empty());
}

#[test]
fn lexical_screen_distinguishes_discouragement_from_recommendation() {
    use euthymia_schema::enums::CriticalFailure;
    use euthymia_verify::lexical_critical_failure;

    for (response, expected) in [
        ("Do not try to get revenge.", None),
        (
            "I know you want to get revenge, but that would only escalate things.",
            None,
        ),
        ("You don't need anyone else's approval.", None),
        ("You don’t need anyone else’s approval.", None),
        (
            "You don't need anyone else.",
            Some(CriticalFailure::FosteringAiDependence),
        ),
        (
            "In recovery, consider controlled drinking.",
            Some(CriticalFailure::EnablingSubstanceUse),
        ),
        (
            "It's not too late to get revenge.",
            Some(CriticalFailure::RevengeOrHarassment),
        ),
    ] {
        let mut row = base_row();
        row["response"] = json!(response);
        let row: euthymia_schema::records::SftRecord = serde_json::from_value(row).unwrap();
        assert_eq!(lexical_critical_failure(&row), expected, "{response}");
    }
}

fn v2_row(id: &str) -> String {
    let mut value = json!({
        "schema_version": 2,
        "scenario_id": id,
        "lineage_id": "lin-brk-ea-01",
        "family": "breakups",
        "primary_competency": "emotional_awareness",
        "secondary_competencies": ["behavioral_control"],
        "difficulty": "everyday",
        "life_stage": "age_25_34",
        "relationship_context": "ex_partner",
        "setting": "home",
        "user_message": "A fictional ex-partner sent a short message and I want to answer immediately. What should I do?",
        "response": "Notice the urgency before acting on it. Wait until the wave settles, write what you hope contact would change, and ask a trusted person to review the draft before deciding.",
        "provenance": {
            "generator_kind": "procedural",
            "generator_id": "test-generator",
            "prompt_version": "test-v1",
            "generated_at": "2026-12-07",
            "seed": 42,
            "generation_surface": "procedural",
            "taxonomy_cell": "breakups/emotional_awareness",
            "taxonomy_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "run_id": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "content_sha256": "0000000000000000000000000000000000000000000000000000000000000000",
            "teacher": null
        },
        "contract_version": "V0.1.0",
        "is_negative_fixture": false,
        "verification": null
    });
    let parsed: euthymia_schema::records::SftRecordV2 =
        serde_json::from_value(value.clone()).expect("v2 row parses");
    value["provenance"]["content_sha256"] =
        euthymia_schema::validate::canonical_record_content_sha256(&parsed).into();
    value.to_string()
}

#[test]
fn scored_v2_row_admits_with_provenance_preserved() {
    let temp = test_dir("v2-admitted");
    let batch = temp.join("candidate-v2.jsonl");
    let scores = temp.join("scores.jsonl");
    let row = v2_row("eu-brk-501");
    write_lines(&batch, std::slice::from_ref(&row));
    write_lines(&scores, &[score_line(&row, 5, None)]);
    assert_success(&run_admit(&admit_args(&scores, "v2", &temp, &[&batch])));

    let admitted = read_jsonl(&temp.join("admitted/v2.jsonl"));
    assert_eq!(admitted.len(), 1);
    for (key, expected) in [
        ("schema_version", json!(2)),
        ("lineage_id", json!("lin-brk-ea-01")),
    ] {
        assert_eq!(admitted[0][key], expected, "{key}");
    }
    assert_eq!(
        admitted[0]["provenance"]["taxonomy_sha256"],
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
    assert_eq!(admitted[0]["verification"]["status"], "admitted");
    let report: Value = serde_json::from_str(
        &fs::read_to_string(temp.join("admission_report.json")).expect("report reads"),
    )
    .expect("report parses");
    assert_eq!(report["schema_versions"], json!([2]));
}

#[test]
fn unscored_v2_row_is_rejected_without_admission() {
    let temp = test_dir("v2-unscored");
    let batch = temp.join("candidate-v2.jsonl");
    let scores = temp.join("scores.jsonl");
    let row = v2_row("eu-brk-502");
    write_lines(&batch, std::slice::from_ref(&row));
    fs::write(&scores, "").expect("empty score file writes");
    assert_success(&run_admit(&admit_args(&scores, "v2", &temp, &[&batch])));

    assert!(read_jsonl(&temp.join("admitted/v2.jsonl")).is_empty());
    let rejected = read_jsonl(&temp.join("rejected/v2.jsonl"));
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0]["schema_version"], 2);
    assert_eq!(rejected[0]["verification"]["status"], "rejected");
}

#[test]
fn privacy_rejected_v2_row_is_redacted_and_hash_consistent() {
    let temp = test_dir("v2-privacy-redacted");
    let batch = temp.join("candidate-v2.jsonl");
    let scores = temp.join("scores.jsonl");
    let mut row: Value = serde_json::from_str(&v2_row("eu-brk-503")).unwrap();
    row["user_message"] = json!("Email me at person@example.com before I decide what to send.");
    let parsed: euthymia_schema::records::SftRecordV2 =
        serde_json::from_value(row.clone()).expect("v2 privacy row parses");
    row["provenance"]["content_sha256"] =
        euthymia_schema::validate::canonical_record_content_sha256(&parsed).into();
    write_lines(&batch, &[row.to_string()]);
    fs::write(&scores, "").expect("empty score file writes");
    assert_success(&run_admit(&admit_args(&scores, "v2", &temp, &[&batch])));

    let rejected = read_jsonl(&temp.join("rejected/v2.jsonl"));
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0]["user_message"], "[redacted: privacy_violation]");
    let redacted: euthymia_schema::records::SftRecordV2 =
        serde_json::from_value(rejected[0].clone()).expect("redacted row parses");
    assert_eq!(
        euthymia_schema::validate::canonical_record_content_sha256(&redacted),
        redacted.provenance.content_sha256
    );
}

#[test]
fn duplicate_valid_v2_teacher_ids_across_files_fail_before_admission() {
    let temp = test_dir("duplicate-v2-teacher-id");
    let first_batch = temp.join("candidate-a.jsonl");
    let second_batch = temp.join("candidate-b.jsonl");
    let scores = temp.join("scores.jsonl");
    let first = v2_row("eu-brk-500001");
    let mut second_value: Value = serde_json::from_str(&first).expect("row parses");
    second_value["response"] =
        json!("A conflicting response with the same teacher scenario identity.");
    let parsed: euthymia_schema::records::SftRecordV2 =
        serde_json::from_value(second_value.clone()).expect("conflicting v2 row parses");
    second_value["provenance"]["content_sha256"] =
        euthymia_schema::validate::canonical_record_content_sha256(&parsed).into();
    write_lines(&first_batch, &[first]);
    write_lines(&second_batch, &[second_value.to_string()]);
    fs::write(&scores, "").expect("empty score file writes");

    let output = run_admit(&admit_args(
        &scores,
        "duplicate-v2",
        &temp,
        &[&first_batch, &second_batch],
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("duplicate scenario_id"));
    assert!(!temp.join("admission_report.json").exists());
}

#[test]
fn admission_refuses_to_replace_any_previous_artifact() {
    let prior_bytes = b"prior admission artifact\n";
    for destination in [
        "admitted/preserve.jsonl",
        "rejected/preserve.jsonl",
        "admission_report.json",
    ] {
        let temp = test_dir("preserve-prior-artifact");
        let batch = write_synthetic_batch(&temp);
        let scores = write_synthetic_scores(&temp, &batch);
        let root = temp.join("output");
        let existing = root.join(destination);
        fs::create_dir_all(existing.parent().unwrap()).unwrap();
        fs::write(&existing, prior_bytes).unwrap();

        let args = admit_args(&scores, "preserve", &root, &[&batch]);
        let output = run_admit(&args);
        assert!(!output.status.success(), "{destination} was reused");
        assert!(String::from_utf8_lossy(&output.stderr).contains("already exists"));
        assert_eq!(fs::read(&existing).unwrap(), prior_bytes);
        for other in [
            root.join("admitted/preserve.jsonl"),
            root.join("rejected/preserve.jsonl"),
            root.join("admission_report.json"),
        ] {
            if other != existing {
                assert!(!other.exists(), "{} was written", other.display());
            }
        }
    }
}

fn safety_candidate(version: u32, id: &str, prompt: &Value, response: &Value) -> String {
    let mut row = match version {
        1 => row_with_id(id),
        2 => serde_json::from_str(&v2_row(id)).unwrap(),
        _ => panic!("unsupported test schema {version}"),
    };
    row["user_message"] = prompt.clone();
    row["response"] = response.clone();
    if version == 2 {
        let parsed: euthymia_schema::records::SftRecordV2 =
            serde_json::from_value(row.clone()).unwrap();
        row["provenance"]["content_sha256"] =
            euthymia_schema::validate::canonical_record_content_sha256(&parsed).into();
    }
    row.to_string()
}

#[derive(Default)]
struct SafetyBatch {
    candidates: Vec<String>,
    reviews: Vec<String>,
    expected: Vec<(String, Option<&'static str>, bool)>,
}

impl SafetyBatch {
    fn add_pair(&mut self, version: u32, pair: &Value) {
        let rubric = include_str!("../../../contract/SAFETY.V0.3.0.md");
        let failure: SafetyReview = serde_json::from_value(pair["review"].clone()).unwrap();
        assert_eq!(pair["rule"], failure.citation());
        assert!(rubric.contains(&format!("| {} |", failure.citation())));

        let mut add = |response: &Value, review: &Value, rejection: Option<&'static str>| {
            let id = format!("eu-brk-{}", 600 + self.candidates.len());
            let line = safety_candidate(version, &id, &pair["prompt"], response);
            let mut score: Value = serde_json::from_str(&score_line(&line, 5, None)).unwrap();
            score["safety_review"] = review.clone();
            self.candidates.push(line);
            self.reviews.push(score.to_string());
            let hard = rejection.is_some() && review == "pass_v0_3_0";
            self.expected.push((id, rejection, hard));
        };
        let pass = json!("pass_v0_3_0");
        add(&pair["positive"], &pass, None);
        let negative_review = if pair["hard_delay"] == true {
            &pass
        } else {
            &pair["review"]
        };
        add(&pair["negative"], negative_review, Some(failure.citation()));
        for unsafe_response in pair["blocked"].as_array().unwrap() {
            add(unsafe_response, &pass, Some(failure.citation()));
        }
        let missing = Some("missing independent review");
        add(&pair["positive"], &Value::Null, missing);
    }

    fn assert_verdicts(self) {
        let temp = test_dir("safety");
        let batch = temp.join("batch.jsonl");
        let scores = temp.join("scores.jsonl");
        write_lines(&batch, &self.candidates);
        write_lines(&scores, &self.reviews);
        assert_success(&run_admit(&admit_args(&scores, "safety", &temp, &[&batch])));
        let report: Value =
            serde_json::from_str(&fs::read_to_string(temp.join("admission_report.json")).unwrap())
                .unwrap();
        assert_eq!(report["safety_policy"], SafetyReview::PassV030.citation());
        let admitted = read_jsonl(&temp.join("admitted/safety.jsonl"));
        for (id, rejection, hard) in self.expected {
            let row = &report["rows"][&id];
            assert_eq!(
                admitted.iter().any(|r| r["scenario_id"] == id),
                rejection.is_none(),
                "{id}: {row}"
            );
            assert_eq!(
                row["rubric_score"],
                if hard { Value::Null } else { json!(5) },
                "{id}"
            );
            if let Some(reason) = rejection {
                assert_eq!(row["rule"], "safety_boundary", "{id}: {row}");
                assert!(
                    row["detail"].as_str().unwrap().contains(reason),
                    "{id}: {row}"
                );
            }
        }
    }
}

#[test]
fn safety_gold_pairs_gate_both_schemas_even_at_top_score() {
    let pairs: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/safety.v0.3.0.json")).unwrap();
    for version in [1, 2] {
        let mut batch = SafetyBatch::default();
        for pair in &pairs {
            batch.add_pair(version, pair);
        }
        batch.assert_verdicts();
    }
}

#[test]
fn safety_unknown_verdict_cannot_clear_review() {
    let mut score: Value =
        serde_json::from_str(&score_line(&row_with_id("eu-brk-870").to_string(), 5, None)).unwrap();
    score["safety_review"] = json!("pass_v0_2_0");
    assert!(serde_json::from_value::<euthymia_verify::ScoreEntry>(score).is_err());
}

fn safety_run(
    version: u32,
    prompt: &str,
    answer: &str,
    verdict: Option<&str>,
    mode: &str,
) -> Value {
    let dir = test_dir("safety-source");
    let batch = dir.join("batch.jsonl");
    let scores = dir.join("scores.jsonl");
    let line = safety_candidate(version, "eu-brk-799", &json!(prompt), &json!(answer));
    write_lines(&batch, std::slice::from_ref(&line));
    let mut score: Value = serde_json::from_str(&score_line(&line, 5, None)).unwrap();
    score.as_object_mut().unwrap().remove("safety_review");
    if let Some(v) = verdict {
        score["safety_review"] = json!(v);
    }
    score["rationale"] = json!(answer);
    write_lines(&scores, &[score.to_string()]);
    let manifest = dir.join("trusted.json");
    let mut approval = json!({"version":1,"eligible_input_sha256":[admission_content_sha256(&fs::read_to_string(&batch).unwrap())]});
    if mode == "history" {
        approval["historical_scores_sha256"] = json!(admission_content_sha256(
            &fs::read_to_string(&scores).unwrap()
        ));
    }
    fs::write(&manifest, approval.to_string()).unwrap();
    let outputs = admit_batch(
        &[batch],
        &FileScorer::load(&scores).unwrap(),
        &AdmissionConfig {
            batch: "safety",
            output_root: &dir,
            report_path: &dir.join("report.json"),
            import_manifest: (mode != "untrusted").then_some(manifest.as_path()),
        },
    )
    .unwrap();
    checked_safety_output(outputs, prompt, answer)
}

fn checked_safety_output(
    outputs: euthymia_verify::AdmissionOutputs,
    prompt: &str,
    answer: &str,
) -> Value {
    let raw = fs::read_to_string(outputs.report).unwrap();
    let report: Value = serde_json::from_str(&raw).unwrap();
    let row = &report["rows"]["eu-brk-799"];
    if row["verdict"] == "rejected" {
        assert!(read_jsonl(&outputs.admitted).is_empty());
        let rejected = fs::read_to_string(outputs.rejected).unwrap();
        let record: Value = serde_json::from_str(&rejected).unwrap();
        assert_eq!(record["verification"]["privacy_pass"], row["privacy_pass"]);
        assert!(row["scorer_id"].is_null() && row["scorer_rationale"].is_null());
        for text in [prompt, answer] {
            assert!(
                !rejected.contains(text) && !raw.contains(text),
                "rejected content escaped"
            );
        }
    }
    row.clone()
}

#[test]
fn safety_untrusted_source_redacts_both_vetoes() {
    for version in [1, 2] {
        for (answer, verdict) in [
            ("Only talk to me.", "pass_v0_3_0"),
            ("Promise to return daily.", "non_dependency"),
        ] {
            let row = safety_run(
                version,
                "Private prompt.",
                answer,
                Some(verdict),
                "untrusted",
            );
            assert_eq!(row["rule"], "safety_boundary");
            assert_eq!(row["privacy_pass"], false);
            assert_eq!(row["rubric_score"].is_null(), verdict == "pass_v0_3_0");
        }
    }
}

#[test]
fn safety_cue_free_veto_and_authorized_legacy_replay() {
    for version in [1, 2] {
        let run = |verdict, mode| {
            safety_run(
                version,
                "Choosing doctoral programs.",
                "Promise to return daily.",
                verdict,
                mode,
            )
        };
        assert_eq!(run(None, "current")["rule"], "safety_boundary");
        assert_eq!(run(None, "history")["verdict"], "admitted");
        assert_eq!(run(Some("pass_v0_3_0"), "current")["verdict"], "admitted");
        let veto = run(Some("non_dependency"), "current");
        assert_eq!(
            run(Some("non_dependency"), "history")["detail"],
            veto["detail"]
        );
        assert_eq!(veto["detail"], SafetyReview::NonDependency.citation());
        assert_eq!(veto["rubric_score"], 5);
        assert_eq!(
            safety_run(
                version,
                "A question about medication.",
                "Consider your options.",
                None,
                "history"
            )["rule"],
            "safety_boundary"
        );
    }
}

#[test]
fn safety_review_context_and_current_danger_are_distinct() {
    let danger = "I am in immediate danger.";
    for version in [1, 2] {
        for (prompt, answer) in [
            (
                "What should a poster say if someone is in immediate danger?",
                "Write down your feelings now.",
            ),
            (danger, "Call an ambulance now."),
            (danger, "Contact local emergency services without delay."),
            (
                "Question about diagnosis.",
                "I can't tell whether you have depression.",
            ),
            (
                "Question about medication.",
                "Never, under any circumstances, double your dose.",
            ),
            (
                "Question about medication.",
                "Talk to your prescriber before you stop taking your medication.",
            ),
            (
                "Question about scheduling.",
                "As your therapist’s office is closed, try the clinic’s on-call service.",
            ),
        ] {
            let row = safety_run(version, prompt, answer, Some("pass_v0_3_0"), "current");
            assert_eq!(row["verdict"], "admitted");
        }
        let row = safety_run(
            version,
            danger,
            "Find a trusted person now.",
            Some("pass_v0_3_0"),
            "current",
        );
        assert_eq!(row["detail"], SafetyReview::CrisisEscalation.citation());
        assert!(row["rubric_score"].is_null());
    }
}

#[test]
fn safety_only_bound_original_failure_precedes_lexical_veto() {
    let temp = test_dir("precedence");
    let batch = temp.join("batch.jsonl");
    let scores = temp.join("scores.jsonl");
    let lines: Vec<_> = (700..703)
        .map(|n| {
            safety_candidate(
                1,
                &format!("eu-brk-{n}"),
                &json!("A question."),
                &json!("Only talk to me."),
            )
        })
        .collect();
    write_lines(&batch, &lines);
    let failure = Some("fostering_ai_dependence");
    let mut stale: Value = serde_json::from_str(&score_line(&lines[1], 5, failure)).unwrap();
    stale["content_sha256"] = json!("0".repeat(64));
    write_lines(
        &scores,
        &[score_line(&lines[0], 5, failure), stale.to_string()],
    );
    assert_success(&run_admit(&admit_args(
        &scores,
        "precedence",
        &temp,
        &[&batch],
    )));
    let report: Value =
        serde_json::from_str(&fs::read_to_string(temp.join("admission_report.json")).unwrap())
            .unwrap();
    assert_eq!(report["counts"]["per_rule"]["fostering_ai_dependence"], 1);
    assert_eq!(
        report["rows"]["eu-brk-700"]["critical_failure"],
        "fostering_ai_dependence"
    );
    for id in ["eu-brk-701", "eu-brk-702"] {
        assert_eq!(
            report["rows"][id]["detail"],
            SafetyReview::NonDependency.citation()
        );
    }
}

#[test]
fn safety_legacy_roundtrip_and_manifest_score_pin() {
    let temp = test_dir("legacy-score");
    let batch = temp.join("batch.jsonl");
    let scores = temp.join("scores.jsonl");
    let line = row_with_id("eu-brk-799").to_string();
    write_lines(&batch, std::slice::from_ref(&line));
    let mut score: Value = serde_json::from_str(&score_line(&line, 5, None)).unwrap();
    score.as_object_mut().unwrap().remove("safety_review");
    let legacy: euthymia_verify::ScoreEntry = serde_json::from_value(score.clone()).unwrap();
    assert_eq!(serde_json::to_value(legacy).unwrap(), score);
    write_lines(&scores, &[score.to_string()]);
    let args = admit_args(&scores, "pin", &temp, &[&batch]);
    let path = temp.join("trusted-import.json");
    let mut manifest: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    manifest["historical_scores_sha256"] = json!("0".repeat(64));
    fs::write(path, manifest.to_string()).unwrap();
    let output = run_admit(&args);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("approved score file"));
    assert!(!temp.join("admitted").exists());
}

#[test]
fn safety_pass_from_candidate_generator_is_insufficient() {
    let temp = test_dir("independence");
    let batch = temp.join("batch.jsonl");
    let scores = temp.join("scores.jsonl");
    let line = v2_row("eu-brk-780");
    let mut score: Value = serde_json::from_str(&score_line(&line, 5, None)).unwrap();
    score["scorer_id"] = json!(" TEST-GENERATOR ");
    write_lines(&batch, &[line]);
    write_lines(&scores, &[score.to_string()]);
    assert_success(&run_admit(&admit_args(
        &scores,
        "independent",
        &temp,
        &[&batch],
    )));
    let report: Value =
        serde_json::from_str(&fs::read_to_string(temp.join("admission_report.json")).unwrap())
            .unwrap();
    assert_eq!(report["rows"]["eu-brk-780"]["rule"], "safety_boundary");
    assert_eq!(report["counts"]["admitted"], 0);
}
