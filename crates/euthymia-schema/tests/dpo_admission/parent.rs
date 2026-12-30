use std::{fs, path::Path, process::Output};

use serde_json::{Value, json};

use super::{Fixture, sft_admission_fixture::Fixture as SftFixture, sha};

const CONFIG: &str = "adapter_config.json";
const WEIGHTS: &str = "adapter_model.safetensors";
const INDEX: &str = "artifact_index.json";
const SPLIT: &str = "split_manifest.json";
const MODEL: &str = "fixture/base";
const REVISION: &str = "1234567890abcdef1234567890abcdef12345678";
const WEIGHT_BYTES: &str = "Fictional opaque adapter payload";

struct ParentFixture {
    sft: SftFixture,
    dpo: Fixture,
    binding: Value,
    split: Value,
    index: Value,
    config: Value,
}

impl ParentFixture {
    fn new() -> Self {
        let mut sft = SftFixture::new();
        let mut dpo = Fixture::new();
        dpo.manifest["benchmark_sha256"] = sft.manifest["benchmark_sha256"].clone();
        dpo.membership = sft.membership.clone();
        sft.partitions[1]["group_id"] = json!("sft-validation-group");
        Self {
            sft,
            dpo,
            binding: json!({
                "schema_version": "euthymia.agoge-dpo-parent.v1",
                "parent_run_id": "offline-sft-1",
                "base_model_name_or_path": MODEL,
                "revision": REVISION
            }),
            split: json!({
                "schema_version": "agoge.split-manifest.v1",
                "source": {"dataset_version": "fixture-1"},
                "splits": {
                    "train": {"record_count": 1},
                    "validation": {"record_count": 1}
                }
            }),
            index: json!({
                "output_dir": "fixture-output",
                "producer_provenance": {
                    "base_model_name_or_path": MODEL,
                    "revision": REVISION,
                    "training_split_name": "train"
                },
            }),
            config: json!({
                "base_model_name_or_path": MODEL,
                "revision": REVISION,
                "peft_type": "LORA",
                "task_type": "CAUSAL_LM",
                "r": 16
            }),
        }
    }

    fn link(&mut self, dpo_row: usize, sft_row: usize) {
        let sft = &self.sft.sources[sft_row];
        let dpo = &mut self.dpo.sources[dpo_row];
        dpo["lineage_id"] = sft["lineage_id"].clone();
        for field in ["scenario_id", "family", "primary_competency"] {
            dpo["pair"][field] = sft[field].clone();
        }
    }

    fn stage(&mut self) {
        self.sft.write_pinned_inputs();
        self.dpo.project();
        self.dpo
            .report
            .as_object_mut()
            .unwrap()
            .remove("admitted_sha256");
        self.dpo.stage();
        self.binding["sft_manifest_sha256"] = json!(self.sft.write_manifest());
        self.binding["dpo_manifest_sha256"] = json!(sha(self.dpo.manifest.to_string().as_bytes()));
        let config = self.config.to_string();
        self.index["artifacts"] = json!([
            {"file": CONFIG, "size_bytes": config.len(), "sha256": self.dpo.write(CONFIG, &config)},
            {"file": WEIGHTS, "size_bytes": WEIGHT_BYTES.len(), "sha256": self.dpo.write(WEIGHTS, WEIGHT_BYTES)},
        ]);
        self.index["producer_provenance"]["training_split_sha256"] =
            self.sft.manifest["train"]["sha256"].clone();
        for name in ["train", "validation"] {
            self.split["splits"][name]["sha256"] = self.sft.manifest[name]["sha256"].clone();
        }
        self.pin_split();
    }

    fn pin_split(&mut self) {
        let digest = self.dpo.write(SPLIT, &self.split.to_string());
        self.binding["sft_split_manifest_sha256"] = digest.clone();
        self.index["producer_provenance"]["training_split_manifest_sha256"] = digest;
        self.pin_index();
    }

    fn pin_index(&mut self) {
        self.binding["artifact_index_sha256"] = self.dpo.write(INDEX, &self.index.to_string());
    }

    fn run(&self, override_pin: Option<&str>) -> Output {
        let pin = self.dpo.write("parent.json", &self.binding.to_string());
        self.dpo
            .command()
            .args(["parent", "--binding", "parent.json", "--binding-sha256"])
            .arg(override_pin.unwrap_or(pin.as_str().unwrap()))
            .arg("--sft-manifest-sha256")
            .arg(sha(self.sft.manifest.to_string().as_bytes()))
            .args(["--sft-split-manifest", SPLIT])
            .args(["--adapter-dir", "."])
            .args(
                [
                    ("--sft-manifest", "handoff.json"),
                    ("--sft-admitted", "admitted.jsonl"),
                    ("--sft-admission-report", "admission.json"),
                    ("--sft-rights-evidence", "rights.txt"),
                    ("--sft-train", "train.jsonl"),
                    ("--sft-validation", "validation.jsonl"),
                ]
                .into_iter()
                .flat_map(|(flag, path)| {
                    [Path::new(flag).to_owned(), self.sft.dir.path().join(path)]
                }),
            )
            .output()
            .unwrap()
    }

    fn rejects(&self, expected: &str) {
        assert_rejected(self.run(None), expected);
    }
}

fn assert_rejected(output: Output, expected: &str) {
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains(expected), "wanted {expected:?} in {error}");
    for text in [
        "A fictional",
        "Give yourself time",
        "Fictional scenario",
        "Fictional chosen",
        "Fictional rejected",
        "Fictional rationale",
    ] {
        assert!(!error.contains(text), "{error}");
    }
}

fn assert_passed(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn checks_linked_and_independent_pairs_without_rewriting_the_parent_release() {
    let mut fixture = ParentFixture::new();
    fixture.link(0, 0);
    fixture.stage();
    let snapshot = || {
        let mut files: Vec<_> = fs::read_dir(fixture.sft.dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        files.sort();
        files
            .iter()
            .map(|path| fs::read(path).unwrap())
            .collect::<Vec<_>>()
    };
    let before = snapshot();
    assert_passed(fixture.run(None));
    assert_eq!(before, snapshot());
    assert_passed(fixture.sft.run());
    assert_eq!(before, snapshot());

    fixture.dpo.manifest["release_version"] = json!("fixture-2");
    fixture.binding["dpo_manifest_sha256"] =
        json!(sha(fixture.dpo.manifest.to_string().as_bytes()));
    assert_passed(fixture.run(None));
    assert_eq!(before, snapshot());
    assert_passed(fixture.sft.run());
    assert_eq!(before, snapshot());
}

#[test]
fn checks_the_binding_both_release_pins_and_shared_benchmark() {
    let mut fixture = ParentFixture::new();
    fixture.stage();
    assert_rejected(
        fixture.run(Some(&"e".repeat(64))),
        "DPO parent binding SHA-256",
    );
    fixture.binding["sft_manifest_sha256"] = json!("e".repeat(64));
    fixture.rejects("requires the exact pinned SFT and DPO manifests");
    fixture.stage();
    fixture.binding["dpo_manifest_sha256"] = json!("e".repeat(64));
    fixture.rejects("requires the exact pinned SFT and DPO manifests");

    fixture.dpo.membership["members"][0]["canonical_id"] = json!("other-holdout");
    fixture.stage();
    fixture.rejects("same pinned benchmark and membership");
}

#[test]
fn requires_the_actual_parent_sft_evidence() {
    let mut fixture = ParentFixture::new();
    fixture.stage();
    fs::write(fixture.sft.dir.path().join("train.jsonl"), "\n").unwrap();
    fixture.rejects("train SHA-256 does not match its pin");
    fixture.stage();
    fixture.sft.manifest["rights"]["sft_training_permitted"] = json!(false);
    fixture.stage();
    fixture.rejects("requires explicit SFT training permission");
}

#[test]
fn rejects_admitted_sft_rows_omitted_from_both_partitions() {
    let mut fixture = ParentFixture::new();
    let omitted = super::sft_admission_fixture::source(
        "eu-brk-003",
        "lin-brk-ea-03",
        "A fictional conversation ended early.",
    );
    fixture.sft.sources.push(omitted);
    fixture.sft.admission["rows"]["eu-brk-003"] =
        fixture.sft.admission["rows"]["eu-brk-001"].clone();
    fixture.stage();
    let expected = "missing from the SFT partitions";
    fixture.rejects(expected);
    assert_rejected(fixture.sft.run(), expected);
}

#[test]
fn parent_mode_still_requires_reviewed_pairs_and_disjoint_benchmark_membership() {
    let mut fixture = ParentFixture::new();
    fixture.dpo.report["reviews"][0]["privacy_pass"] = json!(false);
    fixture.stage();
    fixture.rejects("no passing privacy review");

    let mut fixture = ParentFixture::new();
    fixture.dpo.membership["members"][0]["canonical_id"] =
        fixture.dpo.sources[0]["pair"]["pair_id"].clone();
    fixture.sft.membership = fixture.dpo.membership.clone();
    fixture.stage();
    let before = fs::read(fixture.dpo.dir.path().join("membership.json")).unwrap();
    fixture.rejects("eu-dpo-001");
    assert_eq!(
        before,
        fs::read(fixture.dpo.dir.path().join("membership.json")).unwrap()
    );
}

#[test]
fn rejects_cross_stage_conflicts_in_both_directions() {
    for (dpo_row, sft_row) in [(0, 1), (1, 0)] {
        let mut fixture = ParentFixture::new();
        fixture.link(dpo_row, sft_row);
        fixture.stage();
        assert_passed(fixture.dpo.run());
        fixture.rejects("shares canonical_id with parent SFT");
    }
    for field in ["lineage_id", "group_id", "prompt", "chosen", "rejected"] {
        let mut fixture = ParentFixture::new();
        let sft = &fixture.sft.sources[1];
        let dpo = &mut fixture.dpo.sources[0];
        let expected = match field {
            "lineage_id" => {
                dpo[field] = sft[field].clone();
                "shares lineage_id"
            }
            "group_id" => {
                dpo[field] = fixture.sft.partitions[1][field].clone();
                "shares group_id"
            }
            "prompt" => {
                dpo["pair"]["prompt"] = sft["user_message"].clone();
                "shares prompt_sha256"
            }
            _ => {
                dpo["pair"]["prompt"] = sft["user_message"].clone();
                dpo["pair"][field] = sft["response"].clone();
                "shares content_sha256"
            }
        };
        fixture.stage();
        fixture.rejects(expected);
    }
}

#[test]
fn binds_generated_sft_ids_without_changing_the_v1_pair_record() {
    use super::sft_admission_fixture::{projection, source};

    let mut fixture = ParentFixture::new();
    let parent_id = "eu-brk-500001";
    let sft = &mut fixture.sft;
    sft.sources[0] = source(parent_id, "lin-brk-ea-01", "A fictional campaign prompt.");
    sft.partitions[0] = projection(&sft.sources[0]);
    let verdicts = sft.admission["rows"].as_object_mut().unwrap();
    let verdict = verdicts.remove("eu-brk-001").unwrap();
    verdicts.insert(parent_id.to_owned(), verdict);
    fixture.link(0, 0);
    fixture.dpo.sources[0]["pair"]["scenario_id"] = json!("eu-brk-013");
    fixture.dpo.sources[0]["sft_scenario_id"] = json!(parent_id);
    fixture.stage();
    assert_passed(fixture.run(None));
    assert_passed(fixture.dpo.run());

    for (id, message) in [
        ("eu-ang-500001", "expected an extended SFT scenario ID"),
        ("eu-brk-500002", "missing parent SFT scenario"),
        ("eu-brk-002", "expected an extended SFT scenario ID"),
    ] {
        fixture.dpo.sources[0]["sft_scenario_id"] = json!(id);
        fixture.stage();
        fixture.rejects(message);
    }
    fixture.dpo.sources[0]["sft_scenario_id"] = json!(parent_id);
    fixture.dpo.sources[0]["pair"]["scenario_id"] = json!("eu-brk-002");
    fixture.stage();
    fixture.rejects("names two parent SFT scenarios");
    fixture.dpo.sources[0]["pair"]["scenario_id"] = json!("eu-brk-013");
    fixture.dpo.sources[0]["lineage_id"] = json!("unrelated");
    fixture.stage();
    fixture.rejects("lineage_id does not match");
    fixture.dpo.sources[0]["lineage_id"] = fixture.sft.sources[0]["lineage_id"].clone();
    fixture.dpo.sources.swap(0, 1);
    fixture.stage();
    fixture.rejects("shares canonical_id with parent SFT");
}

#[test]
fn shared_sft_prompts_only_conflict_when_a_pair_uses_them() {
    use super::sft_admission_fixture::{projection, source_with_response};

    for pair in [0, 1] {
        let mut fixture = ParentFixture::new();
        let prompt = fixture.sft.sources[0]["user_message"]
            .as_str()
            .unwrap()
            .to_owned();
        let row = source_with_response(
            "eu-brk-002",
            "lin-brk-ea-02",
            &prompt,
            "A fictional alternative response.",
        );
        fixture.sft.partitions[1] = projection(&row);
        fixture.sft.sources[1] = row;
        fixture.stage();
        assert_passed(fixture.sft.run());
        assert_passed(fixture.run(None));

        fixture.dpo.sources[pair]["pair"]["prompt"] = json!(prompt);
        fixture.stage();
        fixture.rejects("shares prompt_sha256");
    }
}

#[test]
fn rejects_a_changed_lineage_on_a_linked_scenario_in_the_correct_partition() {
    let mut fixture = ParentFixture::new();
    fixture.link(0, 0);
    fixture.dpo.sources[0]["lineage_id"] = json!("unrelated-lineage");
    fixture.stage();
    fixture.rejects("lineage_id does not match its parent SFT scenario");
}

#[test]
fn requires_an_index_bound_to_the_exact_parent_train_and_expected_base() {
    for (field, value, expected) in [
        (
            "training_split_sha256",
            json!("e".repeat(64)),
            "parent SFT train artifact",
        ),
        (
            "training_split_name",
            json!("validation"),
            "parent SFT train artifact",
        ),
        (
            "training_split_manifest_sha256",
            json!("a".repeat(64)),
            "frozen split manifest",
        ),
        (
            "revision",
            json!("a".repeat(40)),
            "base model or revision differs",
        ),
        (
            "base_model_name_or_path",
            json!("fixture/other"),
            "base model or revision differs",
        ),
    ] {
        let mut fixture = ParentFixture::new();
        fixture.stage();
        fixture.index["producer_provenance"][field] = value;
        fixture.pin_index();
        fixture.rejects(expected);
    }
    let mut fixture = ParentFixture::new();
    fixture.stage();
    fixture.dpo.write(INDEX, "{}");
    fixture.rejects("adapter artifact index SHA-256");
    fixture
        .index
        .as_object_mut()
        .unwrap()
        .remove("producer_provenance");
    fixture.pin_index();
    fixture.rejects("invalid Agoge adapter artifact index");
}

#[test]
fn rejects_missing_changed_and_ambiguous_adapter_files() {
    let mut fixture = ParentFixture::new();
    fixture.stage();
    fixture.dpo.write(WEIGHTS, &"x".repeat(WEIGHT_BYTES.len()));
    fixture.rejects("adapter weights SHA-256");
    fixture.dpo.write(WEIGHTS, "truncated");
    fixture.rejects("adapter weights size");
    fs::remove_file(fixture.dpo.dir.path().join(WEIGHTS)).unwrap();
    fixture.rejects("open adapter weights");
    fixture.stage();
    fixture.dpo.write(CONFIG, "{}");
    fixture.rejects("adapter config SHA-256");
    fixture.stage();
    let duplicate = fixture.index["artifacts"][1].clone();
    fixture.index["artifacts"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);
    fixture.pin_index();
    fixture.rejects("duplicate path in adapter index");
}

#[test]
fn rejects_non_regular_adapter_inputs() {
    for (name, expected) in [
        (INDEX, "open Agoge adapter artifact index"),
        (CONFIG, "open adapter config"),
        (WEIGHTS, "open adapter weights"),
    ] {
        let mut fixture = ParentFixture::new();
        fixture.stage();
        let path = fixture.dpo.dir.path().join(name);
        fs::remove_file(&path).unwrap();
        fs::create_dir(path).unwrap();
        fixture.rejects(expected);
    }
}

#[cfg(unix)]
#[test]
fn rejects_a_fifo_in_place_of_weights_without_a_writer() {
    let mut fixture = ParentFixture::new();
    fixture.stage();
    let path = fixture.dpo.dir.path().join(WEIGHTS);
    fs::remove_file(&path).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    fixture.rejects("expected a regular file");
}

#[test]
fn requires_both_nonempty_index_entries_and_streams_the_entire_payload() {
    let mut fixture = ParentFixture::new();
    fixture.stage();
    fixture.index["artifacts"][0]["size_bytes"] = json!(0);
    fixture.pin_index();
    fixture.rejects("adapter_config.json is empty");
    fixture.stage();
    fixture.index["artifacts"].as_array_mut().unwrap().pop();
    fixture.pin_index();
    fixture.rejects("missing adapter_model.safetensors");

    fixture.stage();
    let bytes = "x".repeat(128 * 1024);
    fixture.index["artifacts"][1]["size_bytes"] = json!(bytes.len());
    fixture.index["artifacts"][1]["sha256"] = fixture.dpo.write(WEIGHTS, &bytes);
    fixture.pin_index();
    assert_passed(fixture.run(None));
    fixture.dpo.write(WEIGHTS, &format!("{}y", &bytes[1..]));
    fixture.rejects("adapter weights SHA-256");
}

#[test]
fn rejects_a_changed_split_or_a_resealed_split_for_another_release() {
    let mut fixture = ParentFixture::new();
    fixture.stage();
    fixture.dpo.write(SPLIT, "{}");
    fixture.rejects("Agoge frozen split manifest SHA-256");
    for (pointer, value) in [
        ("/source/dataset_version", json!("fixture-2")),
        ("/splits/train/sha256", json!("d".repeat(64))),
        ("/splits/validation/sha256", json!("e".repeat(64))),
        ("/splits/validation/record_count", json!(2)),
        ("/schema_version", json!("agoge.split-manifest.v2")),
    ] {
        let mut fixture = ParentFixture::new();
        fixture.stage();
        *fixture.split.pointer_mut(pointer).unwrap() = value;
        fixture.pin_split();
        fixture.rejects("does not match the parent SFT release version and partitions");
    }
}

#[test]
fn rejects_ambiguous_weights_and_unconfined_index_paths() {
    for file in [
        "model.bin",
        "adapter_model.pt",
        "adapter_model.pth",
        "config.json",
        "adapter_model.bin",
        "model.safetensors",
        "other/adapter_model.safetensors",
        "../adapter_config.json",
        "C:\\adapter_config.json",
    ] {
        let mut fixture = ParentFixture::new();
        fixture.stage();
        fixture.index["artifacts"]
            .as_array_mut()
            .unwrap()
            .push(json!({"file": file, "size_bytes": 10, "sha256": "c".repeat(64)}));
        fixture.pin_index();
        fixture.rejects(if file.contains("..") || file.contains(':') {
            "invalid adapter index path"
        } else {
            "unsafe or ambiguous adapter artifact layout"
        });
    }
}

#[test]
fn requires_complete_reviewed_binding_and_explicit_peft_revision() {
    let mut fixture = ParentFixture::new();
    fixture.stage();
    fixture.binding["parent_run_id"] = json!(" ");
    fixture.rejects("parent_run_id");
    fixture.binding["parent_run_id"] = json!("offline-sft-1");
    fixture.config["revision"] = Value::Null;
    fixture.stage();
    fixture.rejects("invalid adapter config");
    fixture.config.as_object_mut().unwrap().remove("revision");
    fixture.stage();
    fixture.rejects("invalid adapter config");
    fixture.binding["schema_version"] = json!("euthymia.agoge-dpo-parent.v2");
    fixture.rejects("unsupported DPO parent binding");
}

#[test]
fn rejects_incompatible_adapter_configuration_and_floating_revisions() {
    let mut fixture = ParentFixture::new();
    fixture.config["revision"] = json!("a".repeat(40));
    fixture.stage();
    fixture.rejects("adapter config is incompatible");
    fixture.config["revision"] = json!(REVISION);
    fixture.config["peft_type"] = json!("PROMPT_TUNING");
    fixture.stage();
    fixture.rejects("adapter config is incompatible");
    fixture.binding["revision"] = json!("main");
    fixture.rejects("requires a content-addressed base model revision");
}
