use std::{fs, process::Output};

use euthymia_schema::benchmark::PinnedFile;
use serde_json::{Value, json};

mod sft_admission_fixture;
use sft_admission_fixture::{Fixture, jsonl, projection, sha, update_content_hash};

impl Fixture {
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
    fixture.repin_admitted_rows();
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
    update_content_hash(&mut fixture.sources[0]);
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
    update_content_hash(row);
    fixture.repin_admitted_rows();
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
fn rejects_a_pinned_unicode_space_only_row_agoge_would_parse() {
    let mut fixture = Fixture::new();
    fixture.write_pinned_inputs();
    let bytes = format!("{}\u{a0}\n", jsonl(&fixture.partitions[..1]));
    fs::write(fixture.dir.path().join("train.jsonl"), &bytes).unwrap();
    fixture.manifest["train"]["sha256"] = json!(sha(bytes.as_bytes()));
    fixture.rejects("train line 2: invalid SFT text projection");
}
