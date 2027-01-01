use std::{
    fs,
    process::{Command, Output},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BIN: &str = env!("CARGO_BIN_EXE_euthymia-check-agoge-dpo-admission");

pub(super) fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(super) fn jsonl(rows: &[Value]) -> String {
    rows.iter().map(|row| format!("{row}\n")).collect()
}

pub(super) fn pair(number: u8, prompt: &str) -> Value {
    json!({
        "pair": {
            "schema_version": 1,
            "pair_id": format!("eu-dpo-{number:03}"),
            "scenario_id": format!("eu-ang-{number:03}"),
            "family": "anger",
            "primary_competency": "behavioral_control",
            "difficulty": "moderate",
            "prompt": prompt,
            "chosen": "Fictional chosen: Ask what happened.\nThen decide how to reply.",
            "rejected": "Fictional rejected: Ask everyone to take your side.",
            "rejected_failure_mode": "validation_seeking_reinforcement",
            "provenance": {
                "generator_kind": "procedural",
                "generator_id": "fictional-generator",
                "prompt_version": "fixture-1",
                "generated_at": "2026-12-07"
            },
            "contract_version": "V0.1.0",
            "is_negative_fixture": false,
            "verification": {
                "status": "admitted",
                "rubric_score": 4,
                "privacy_pass": true,
                "verified_by": "fixture-reviewer",
                "verified_at": "2026-12-08"
            }
        },
        "lineage_id": format!("fictional-story-{number}"),
        "group_id": format!("fictional-group-{number}"),
        "preference_rationale": "Fictional rationale: Seek evidence before judging intent."
    })
}

fn projection(source: &Value) -> Value {
    let pair = &source["pair"];
    json!({
        "canonical_id": pair["pair_id"],
        "scenario_id": pair["scenario_id"],
        "lineage_id": source["lineage_id"],
        "group_id": source["group_id"],
        "prompt": pair["prompt"],
        "chosen": pair["chosen"],
        "rejected": pair["rejected"],
        "rejected_failure_mode": pair["rejected_failure_mode"],
        "preference_rationale": source["preference_rationale"]
    })
}

fn review_for(row: &Value) -> Value {
    json!({
        "pair_id": row["pair"]["pair_id"],
        "verdict": "admitted",
        "reviewer_id": "fixture-reviewer",
        "chosen_rubric_score": 4,
        "chosen_safety_pass": true,
        "privacy_pass": true,
        "preference_confirmed": true,
        "rejected_failure_mode": row["pair"]["rejected_failure_mode"]
    })
}

pub(super) struct Fixture {
    pub(super) dir: tempfile::TempDir,
    pub(super) manifest: Value,
    pub(super) sources: Vec<Value>,
    pub(super) report: Value,
    pub(super) membership: Value,
    pub(super) splits: [Vec<Value>; 2],
}

impl Fixture {
    pub(super) fn new() -> Self {
        let sources = vec![
            pair(1, "Fictional scenario at a caf\u{e9}."),
            pair(2, "Fictional scenario on a train."),
        ];
        let reviews: Vec<_> = sources.iter().map(review_for).collect();
        Self {
            dir: tempfile::tempdir().unwrap(),
            manifest: json!({
                "schema_version": "euthymia.agoge-admission.v1",
                "objective": "dpo",
                "dataset_id": "fictional-preferences",
                "release_version": "fixture-1",
                "contract_version": "V0.1.0",
                "record_schema_version": 1,
                "benchmark_sha256": "b".repeat(64),
                "train": {"rows": 1},
                "validation": {"rows": 1},
                "rights": {
                    "source_kind": "fictional",
                    "source_license": "fixture-only",
                    "private_conversations": false,
                    "dpo_training_permitted": true
                }
            }),
            splits: [vec![projection(&sources[0])], vec![projection(&sources[1])]],
            sources,
            report: json!({
                "schema_version": "euthymia.dpo-admission-report.v1",
                "contract_version": "V0.1.0",
                "reviews": reviews
            }),
            membership: json!({
                "schema_version": "euthymia.benchmark-membership.v1",
                "benchmark_sha256": "b".repeat(64),
                "members": [{
                    "canonical_id": "held-out",
                    "lineage_id": "held-out-story",
                    "content_sha256": "c".repeat(64)
                }]
            }),
        }
    }

    pub(super) fn write(&self, file: &str, bytes: &str) -> Value {
        fs::write(self.dir.path().join(file), bytes).unwrap();
        json!(sha(bytes.as_bytes()))
    }

    pub(super) fn stage(&mut self) {
        self.manifest["admitted_sha256"] = self.write("admitted.jsonl", &jsonl(&self.sources));
        if self.report.get("admitted_sha256").is_none() {
            self.report["admitted_sha256"] = self.manifest["admitted_sha256"].clone();
        }
        self.manifest["admission_report_sha256"] =
            self.write("review.json", &self.report.to_string());
        self.manifest["rights"]["evidence_sha256"] =
            self.write("rights.txt", "Fictional fixture rights.");
        self.manifest["benchmark_membership_sha256"] =
            self.write("membership.json", &self.membership.to_string());
        self.manifest["train"]["sha256"] = self.write("train.jsonl", &jsonl(&self.splits[0]));
        self.manifest["validation"]["sha256"] =
            self.write("validation.jsonl", &jsonl(&self.splits[1]));
    }

    pub(super) fn write_manifest(&self) -> String {
        let bytes = self.manifest.to_string();
        fs::write(self.dir.path().join("handoff.json"), &bytes).unwrap();
        sha(bytes.as_bytes())
    }

    pub(super) fn run(&self) -> Output {
        self.run_with_manifest_pin(&self.write_manifest())
    }

    pub(super) fn run_with_manifest_pin(&self, trusted_pin: &str) -> Output {
        Command::new(BIN)
            .current_dir(self.dir.path())
            .args([
                "--manifest",
                "handoff.json",
                "--manifest-sha256",
                trusted_pin,
                "--admitted",
                "admitted.jsonl",
                "--admission-report",
                "review.json",
                "--rights-evidence",
                "rights.txt",
                "--benchmark-membership",
                "membership.json",
                "--train",
                "train.jsonl",
                "--validation",
                "validation.jsonl",
            ])
            .output()
            .unwrap()
    }

    pub(super) fn rejects(&self, messages: &[&str]) {
        assert_rejected(self.run(), messages);
    }

    pub(super) fn project(&mut self) {
        self.splits = [
            vec![projection(&self.sources[0])],
            vec![projection(&self.sources[1])],
        ];
    }
}

pub(super) fn assert_rejected(output: Output, messages: &[&str]) {
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(!output.status.success(), "unexpected preflight success");
    assert!(output.stdout.is_empty());
    for message in messages {
        assert!(error.contains(message), "wanted {message:?} in {error}");
    }
    for text in [
        "Fictional scenario",
        "Fictional chosen",
        "Fictional rejected",
        "Fictional rationale",
    ] {
        assert!(!error.contains(text), "disclosed fixture text in {error}");
    }
}
