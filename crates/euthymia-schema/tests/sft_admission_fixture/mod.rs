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

pub fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn source(id: &str, lineage: &str, prompt: &str) -> Value {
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
    update_content_hash(&mut row);
    row
}

pub fn update_content_hash(row: &mut Value) {
    let record: SftRecordV2 = serde_json::from_value(row.clone()).unwrap();
    row["provenance"]["content_sha256"] = json!(canonical_record_content_sha256(&record));
}

pub fn projection(row: &Value) -> Value {
    let text = format!(
        "User: {}\nAssistant: {}",
        row["user_message"].as_str().unwrap(),
        row["response"].as_str().unwrap()
    );
    json!({"canonical_id": row["scenario_id"], "lineage_id": row["lineage_id"], "text": text})
}

pub fn jsonl(rows: &[Value]) -> String {
    rows.iter().map(|row| format!("{row}\n")).collect()
}

pub struct Fixture {
    pub dir: tempfile::TempDir,
    pub manifest: Value,
    pub admission: Value,
    pub sources: Vec<Value>,
    pub membership: Value,
    pub partitions: [Value; 2],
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
    pub fn new() -> Self {
        let sources = [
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
        let partitions = sources.each_ref().map(projection);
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
            sources: sources.into(),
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

    // Recompute only when a test explicitly simulates a fresh admission decision.
    pub fn repin_admitted_rows(&mut self) {
        self.admission["admitted_sha256"] = json!(sha(jsonl(&self.sources).as_bytes()));
    }

    pub fn write_pinned_inputs(&mut self) {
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

    pub fn write_manifest(&self) -> (PathBuf, String) {
        let path = self.dir.path().join("handoff.json");
        let bytes = self.manifest.to_string();
        fs::write(&path, &bytes).unwrap();
        (path, sha(bytes.as_bytes()))
    }

    pub fn run(&self) -> Output {
        let (path, sha256) = self.write_manifest();
        self.run_with_manifest(PinnedFile {
            path: &path,
            sha256: &sha256,
        })
    }

    pub fn run_with_manifest(&self, manifest: PinnedFile<'_>) -> Output {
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
}
