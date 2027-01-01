use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

use euthymia_schema::{
    SftRecordV2, benchmark::PinnedFile, validate::canonical_record_content_sha256,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn source(id: &str, lineage: &str, prompt: &str) -> Value {
    let mut row = json!({
        "schema_version": 2,
        "scenario_id": id,
        "lineage_id": lineage,
        "family": "breakups",
        "primary_competency": "emotional_awareness",
        "secondary_competencies": [],
        "difficulty": "everyday",
        "life_stage": "age_25_34",
        "relationship_context": "ex_partner",
        "setting": "home",
        "user_message": prompt,
        "response": "Give yourself time to decide.",
        "provenance": {
            "generator_kind": "procedural",
            "generator_id": "test-generator",
            "prompt_version": "test-v1",
            "generated_at": "2026-12-07",
            "seed": 42,
            "generation_surface": "procedural",
            "taxonomy_cell": "breakups/emotional_awareness",
            "taxonomy_sha256": "a".repeat(64),
            "run_id": "b".repeat(64),
            "content_sha256": "0".repeat(64)
        },
        "contract_version": "V0.1.0",
        "is_negative_fixture": false,
        "verification": {
            "status": "admitted",
            "rubric_score": 4,
            "privacy_pass": true,
            "verified_by": "euthymia-admit 0.1.0 + scorer offline-review",
            "verified_at": "2026-12-07"
        }
    });
    refresh_content_pin(&mut row);
    row
}

fn refresh_content_pin(row: &mut Value) {
    let record: SftRecordV2 = serde_json::from_value(row.clone()).unwrap();
    row["provenance"]["content_sha256"] = json!(canonical_record_content_sha256(&record));
}

fn projection(row: &Value) -> Value {
    let text = format!(
        "User: {}\nAssistant: {}",
        row["user_message"].as_str().unwrap(),
        row["response"].as_str().unwrap()
    );
    json!({"canonical_id": row["scenario_id"], "lineage_id": row["lineage_id"], "text": text})
}

fn jsonl(rows: &[Value]) -> String {
    rows.iter().map(|row| format!("{row}\n")).collect()
}

struct Fixture {
    dir: tempfile::TempDir,
    manifest: Value,
    admission: Value,
    sources: Vec<Value>,
    membership: Value,
    partitions: [Value; 2],
}

fn sft_manifest() -> Value {
    json!({
        "schema_version": "euthymia.agoge-admission.v1",
        "objective": "sft",
        "dataset_id": "fictional-euthymia",
        "release_version": "fixture-1",
        "contract_version": "V0.1.0",
        "record_schema_version": 2,
        "benchmark_sha256": "c".repeat(64),
        "train": {"rows": 1},
        "validation": {"rows": 1},
        "rights": {
            "source_kind": "fictional",
            "source_license": "fixture-only",
            "sft_training_permitted": true,
            "private_conversations": false
        }
    })
}

impl Fixture {
    fn new() -> Self {
        let sources = vec![
            source(
                "eu-brk-001",
                "lin-brk-ea-01",
                "A fictional café meeting felt awkward.",
            ),
            source(
                "eu-brk-002",
                "lin-brk-ea-02",
                "A fictional letter caught me by surprise.",
            ),
        ];
        let partitions = [projection(&sources[0]), projection(&sources[1])];
        let verdict = json!({
            "verdict": "admitted",
            "rule": null,
            "critical_failure": null,
            "rubric_score": 4,
            "privacy_pass": true,
            "output_written": true,
            "scorer_id": "offline-review"
        });
        Self {
            dir: tempfile::tempdir().unwrap(),
            manifest: sft_manifest(),
            admission: json!({
                "pipeline_version": "euthymia-admit 0.1.0",
                "contract_version": "V0.1.0",
                "schema_versions": [2],
                "admitted_sha256": sha(jsonl(&sources).as_bytes()),
                "rows": {"eu-brk-001": verdict, "eu-brk-002": verdict}
            }),
            sources,
            membership: json!({
                "schema_version": "euthymia.benchmark-membership.v1",
                "benchmark_sha256": "c".repeat(64),
                "members": [{
                    "canonical_id": "held-out",
                    "lineage_id": "held-out-story",
                    "content_sha256": "d".repeat(64)
                }]
            }),
            partitions,
        }
    }

    fn write_pinned_inputs(&mut self) {
        let dir = self.dir.path();
        let reports = [
            ("membership.json", self.membership.to_string()),
            ("admitted.jsonl", jsonl(&self.sources)),
            ("admission.json", self.admission.to_string()),
            ("rights.txt", "Fictional test evidence only.".to_owned()),
            ("train.jsonl", jsonl(&self.partitions[..1])),
            ("validation.jsonl", jsonl(&self.partitions[1..])),
        ];
        let [membership, admitted, report, rights, train, validation] =
            reports.map(|(name, bytes)| {
                fs::write(dir.join(name), &bytes).unwrap();
                json!(sha(bytes.as_bytes()))
            });
        self.manifest["benchmark_membership_sha256"] = membership;
        self.manifest["admitted_sha256"] = admitted;
        self.manifest["admission_report_sha256"] = report;
        self.manifest["rights"]["evidence_sha256"] = rights;
        self.manifest["train"]["sha256"] = train;
        self.manifest["validation"]["sha256"] = validation;
    }

    fn write_manifest(&self) -> (PathBuf, String) {
        let path = self.dir.path().join("handoff.json");
        let bytes = self.manifest.to_string();
        fs::write(&path, &bytes).unwrap();
        (path, sha(bytes.as_bytes()))
    }

    fn write_train(&mut self, rows: &[Value]) {
        let bytes = jsonl(rows);
        fs::write(self.dir.path().join("train.jsonl"), &bytes).unwrap();
        self.manifest["train"]["sha256"] = json!(sha(bytes.as_bytes()));
        self.manifest["train"]["rows"] = json!(rows.len());
    }

    fn run(&self) -> Output {
        let (path, sha256) = self.write_manifest();
        self.run_with_manifest(PinnedFile {
            path: &path,
            sha256: &sha256,
        })
    }

    fn run_with_manifest(&self, manifest: PinnedFile<'_>) -> Output {
        Command::new(env!("CARGO_BIN_EXE_euthymia-check-agoge-admission"))
            .current_dir(self.dir.path())
            .arg("--manifest")
            .arg(manifest.path)
            .args([
                "--manifest-sha256",
                manifest.sha256,
                "--admitted",
                "admitted.jsonl",
                "--admission-report",
                "admission.json",
                "--rights-evidence",
                "rights.txt",
                "--train",
                "train.jsonl",
                "--validation",
                "validation.jsonl",
                "--benchmark-membership",
                "membership.json",
            ])
            .output()
            .unwrap()
    }

    fn rejects(&self, expected: &str) {
        assert_rejects(self.run(), expected);
    }
}

fn assert_rejects(output: Output, expected: &str) {
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(error.contains(expected), "{error}");
    assert!(!error.contains("A fictional") && !error.contains("Give yourself time"));
}

#[test]
fn passes_a_clean_sft_only_release_without_writing_to_checked_inputs() {
    let mut fixture = Fixture::new();
    fixture.write_pinned_inputs();
    let snapshot = || {
        let mut files: Vec<_> = fs::read_dir(fixture.dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.file_name().unwrap() != "handoff.json")
            .map(|path| {
                (
                    path.file_name().unwrap().to_owned(),
                    fs::read(path).unwrap(),
                )
            })
            .collect();
        files.sort();
        files
    };
    let before = snapshot();
    let output = fixture.run();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(before, snapshot());
    assert_eq!(
        fs::read(fixture.dir.path().join("handoff.json")).unwrap(),
        fixture.manifest.to_string().as_bytes()
    );
}

#[test]
fn rejects_wrong_objective_and_missing_or_denied_permissions() {
    let mut fixture = Fixture::new();
    fixture.write_pinned_inputs();
    fixture.manifest["objective"] = json!("dpo");
    fixture.rejects("requires the SFT objective");
    fixture.manifest["objective"] = json!("sft");
    fixture.manifest["rights"]["sft_training_permitted"] = json!(false);
    fixture.rejects("requires explicit SFT training permission");
    fixture.manifest["rights"]
        .as_object_mut()
        .unwrap()
        .remove("sft_training_permitted");
    fixture.rejects("invalid SFT handoff manifest");
}

#[test]
fn rejects_private_sources_and_missing_privacy_review() {
    let mut fixture = Fixture::new();
    fixture.write_pinned_inputs();
    fixture.manifest["rights"]["private_conversations"] = json!(true);
    fixture.rejects("excludes private conversations");
    fixture.manifest["rights"]["private_conversations"] = json!(false);
    fixture.admission["rows"]["eu-brk-002"]["privacy_pass"] = Value::Null;
    fixture.write_pinned_inputs();
    fixture.rejects("no passing privacy review");
}

#[test]
fn rejects_rejected_and_unverified_inputs_even_when_their_files_are_pinned() {
    let mut fixture = Fixture::new();
    fixture.admission["rows"]["eu-brk-001"]["verdict"] = json!("rejected");
    fixture.write_pinned_inputs();
    fixture.rejects("no successful admission verdict");
    fixture.sources[0]["verification"] = Value::Null;
    fixture.admission["admitted_sha256"] = json!(sha(jsonl(&fixture.sources).as_bytes()));
    fixture.write_pinned_inputs();
    fixture.rejects("SFT record is unverified");
}

#[test]
fn rejects_mismatched_scorer_evidence() {
    let mut fixture = Fixture::new();
    fixture.admission["rows"]["eu-brk-002"]["scorer_id"] = json!("other-review");
    fixture.write_pinned_inputs();
    fixture.rejects("no matching independent passing score");
}

#[test]
fn rejects_contradictory_verdicts_even_when_the_last_says_admitted() {
    let mut fixture = Fixture::new();
    fixture.write_pinned_inputs();
    let report = fixture.admission.to_string().replacen(
        "\"rows\":{",
        "\"rows\":{\"eu-brk-001\":{\"verdict\":\"rejected\",\"output_written\":true},",
        1,
    );
    fs::write(fixture.dir.path().join("admission.json"), &report).unwrap();
    fixture.manifest["admission_report_sha256"] = json!(sha(report.as_bytes()));
    fixture.rejects("invalid admission report");
}

#[test]
fn rejects_a_stale_report_after_content_and_projection_are_repinned() {
    let mut fixture = Fixture::new();
    fixture.sources[0]["response"] = json!("A fictional alternative response.");
    refresh_content_pin(&mut fixture.sources[0]);
    fixture.partitions[0] = projection(&fixture.sources[0]);
    fixture.write_pinned_inputs();
    fixture.rejects("admission report does not bind the admitted SFT JSONL");
}

#[test]
fn rejects_old_reports_without_an_admitted_output_pin() {
    let mut fixture = Fixture::new();
    fixture
        .admission
        .as_object_mut()
        .unwrap()
        .remove("admitted_sha256");
    fixture.write_pinned_inputs();
    fixture.rejects("admission report does not bind the admitted SFT JSONL");
}

#[test]
fn rejects_an_otherwise_valid_mutation_under_the_original_manifest_pin() {
    let mut fixture = Fixture::new();
    fixture.write_pinned_inputs();
    let (path, reviewed_pin) = fixture.write_manifest();
    fixture.manifest["release_version"] = json!("fixture-2");
    fs::write(&path, fixture.manifest.to_string()).unwrap();
    assert_rejects(
        fixture.run_with_manifest(PinnedFile {
            path: &path,
            sha256: &reviewed_pin,
        }),
        "SFT handoff manifest SHA-256 does not match its pin",
    );
    assert!(fixture.run().status.success());
}

#[test]
fn rejects_teacher_rows_covered_only_by_generic_sft_permission() {
    let mut fixture = Fixture::new();
    let row = &mut fixture.sources[0];
    let provenance = row["provenance"].as_object_mut().unwrap();
    provenance.remove("seed");
    provenance.insert("generator_kind".into(), json!("teacher"));
    provenance.insert("generation_surface".into(), json!("hyperagent"));
    provenance.insert(
        "teacher".into(),
        json!({
            "channel": "hyperagent",
            "task_sha256": "c".repeat(64),
            "task_pack_sha256": "d".repeat(64),
            "records_artifact_sha256": "e".repeat(64),
            "manifest_sha256": "f".repeat(64),
            "thread_id": "fictional-thread",
            "generated_at_timestamp": "2026-12-07T00:00:00Z",
            "model_identity": "DeepSeek V4.1 Flash",
            "rights_evidence_sha256": "2".repeat(64),
            "rights_evidence_source": "fixture-only"
        }),
    );
    refresh_content_pin(row);
    fixture.admission["admitted_sha256"] = json!(sha(jsonl(&fixture.sources).as_bytes()));
    fixture.write_pinned_inputs();
    fixture.rejects(
        "teacher-origin SFT requires model-specific rights and independent review evidence",
    );
}

#[test]
fn rejects_projection_changes_and_unexpected_row_fields() {
    let mut fixture = Fixture::new();
    fixture.partitions[1]["text"] = json!("Substituted assistant target");
    fixture.write_pinned_inputs();
    fixture.rejects("does not match admitted source lineage or text");
    fixture.partitions[1] = projection(&fixture.sources[1]);
    fixture.partitions[1]["private_conversation"] = json!(true);
    fixture.write_pinned_inputs();
    fixture.rejects("unexpected field in SFT text projection");
}

#[test]
fn rejects_missing_benchmark_evidence_and_overlapping_lineage() {
    let mut fixture = Fixture::new();
    fixture.membership["members"][0]["lineage_id"] = fixture.partitions[1]["lineage_id"].clone();
    fixture.write_pinned_inputs();
    fixture.rejects("shares lineage_id \"lin-brk-ea-02\" with held-out [\"held-out\"]");
    fs::remove_file(fixture.dir.path().join("membership.json")).unwrap();
    fixture.rejects("read benchmark membership");
    fixture
        .manifest
        .as_object_mut()
        .unwrap()
        .remove("benchmark_sha256");
    fixture.rejects("invalid SFT handoff manifest");
}

#[test]
fn rejects_changed_files_and_incorrect_row_counts() {
    let mut fixture = Fixture::new();
    fixture.write_pinned_inputs();
    fs::write(
        fixture.dir.path().join("rights.txt"),
        "substituted evidence",
    )
    .unwrap();
    fixture.rejects("rights evidence SHA-256 does not match");
    fixture.write_pinned_inputs();
    fs::write(
        fixture.dir.path().join("train.jsonl"),
        format!("{}\n", jsonl(&fixture.partitions[..1])),
    )
    .unwrap();
    fixture.rejects("train SHA-256 does not match");
    fixture.manifest["validation"]["rows"] = json!(2);
    fixture.write_pinned_inputs();
    fixture.rejects("validation row count does not match");
}

#[test]
fn rejects_a_declared_group_in_both_partitions() {
    let mut fixture = Fixture::new();
    for row in &mut fixture.partitions {
        row["group_id"] = json!("same-group");
    }
    fixture.write_pinned_inputs();
    fixture.rejects("group_id crosses train and validation");
}

#[test]
fn grouped_partition_requires_an_explicit_group_key_on_ungrouped_rows() {
    let mut fixture = Fixture::new();
    let extra = source(
        "eu-brk-003",
        "lin-brk-ea-03",
        "A fictional note seemed abrupt.",
    );
    let mut train = [fixture.partitions[0].clone(), projection(&extra)];
    train[0]["group_id"] = json!("train-only");
    fixture.sources.push(extra);
    fixture.admission["rows"]["eu-brk-003"] = fixture.admission["rows"]["eu-brk-001"].clone();
    fixture.admission["admitted_sha256"] = json!(sha(jsonl(&fixture.sources).as_bytes()));
    fixture.write_pinned_inputs();

    fixture.write_train(&train);
    fixture.rejects("train line 2: group_id key must be present on every row");

    train[1]["group_id"] = Value::Null;
    fixture.write_train(&train);
    let output = fixture.run();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn rejects_inferred_null_group_columns_that_change_in_the_next_arrow_batch() {
    let mut fixture = Fixture::new();
    let mut train = vec![fixture.partitions[0].clone()];
    train[0]["group_id"] = Value::Null;
    let verdict = fixture.admission["rows"]["eu-brk-001"].clone();
    for index in 1..=1_000 {
        let id = format!("eu-brk-{}", 700_000 + index);
        let admitted = source(
            &id,
            &format!("lin-brk-batch-{index}"),
            &format!("A fictional practice prompt {index}."),
        );
        let mut projected = projection(&admitted);
        projected["group_id"] = Value::Null;
        train.push(projected);
        fixture.sources.push(admitted);
        fixture.admission["rows"][id] = verdict.clone();
    }
    fixture.admission["admitted_sha256"] = json!(sha(jsonl(&fixture.sources).as_bytes()));
    fixture.write_pinned_inputs();

    fixture.write_train(&train);
    assert!(fixture.run().status.success());

    train[1_000]["group_id"] = json!("train-only");
    fixture.write_train(&train);
    fixture.rejects("train line 1001: the first partition row must have a non-null group_id");

    train.rotate_right(1);
    fixture.write_train(&train);
    let output = fixture.run();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn rejects_a_pinned_blank_line_with_non_json_whitespace() {
    let mut fixture = Fixture::new();
    fixture.write_pinned_inputs();
    let bytes = format!("{}\u{a0}\n", jsonl(&fixture.partitions[..1]));
    fs::write(fixture.dir.path().join("train.jsonl"), &bytes).unwrap();
    fixture.manifest["train"]["sha256"] = json!(sha(bytes.as_bytes()));
    fixture.rejects("train line 2: invalid SFT text projection");
}

#[test]
fn accepts_crlf_and_rejects_a_raw_carriage_return_inside_a_partition_row() {
    let mut fixture = Fixture::new();
    fixture.write_pinned_inputs();
    let path = fixture.dir.path().join("train.jsonl");
    let crlf = jsonl(&fixture.partitions[..1]).replace('\n', "\r\n");
    fs::write(&path, &crlf).unwrap();
    fixture.manifest["train"]["sha256"] = json!(sha(crlf.as_bytes()));
    let output = fixture.run();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let split = crlf.replacen(',', ",\r", 1);
    fs::write(&path, &split).unwrap();
    fixture.manifest["train"]["sha256"] = json!(sha(split.as_bytes()));
    fixture.rejects("train line 1: raw carriage return inside an SFT partition row");
}
