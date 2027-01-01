use std::fs;

use serde_json::{Value, json};

use super::{CONFIG, INDEX, ParentFixture, REVISION, SPLIT, WEIGHTS, assert_passed, weight_bytes};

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
    let mut bytes = weight_bytes(4);
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(fixture.dpo.dir.path().join(WEIGHTS), bytes).unwrap();
    fixture.rejects("adapter weights SHA-256");
    fixture.dpo.write(WEIGHTS, "truncated");
    fixture.rejects("adapter weights size");
    fs::remove_file(fixture.dpo.dir.path().join(WEIGHTS)).unwrap();
    fixture.rejects("open adapter weights");
    fixture.stage();
    fixture
        .dpo
        .write(CONFIG, &"x".repeat(fixture.config.to_string().len()));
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
fn rejects_adapter_config_size_mismatches_before_digest_or_json_checks() {
    let mut fixture = ParentFixture::new();
    fixture.stage();
    let path = fixture.dpo.dir.path().join(CONFIG);
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(1024 * 1024).unwrap();
    fixture.rejects("adapter config size does not match its index");
    file.set_len(1).unwrap();
    fixture.rejects("adapter config size does not match its index");
    drop(file);
    fixture.stage();
    fixture.index["artifacts"][0]["size_bytes"] = json!(u64::MAX);
    fixture.pin_index();
    fixture.rejects("adapter config size does not match its index");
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
fn rejects_writerless_fifos_for_adapter_inputs() {
    use std::{process::Command, time::Duration};

    for name in [WEIGHTS, CONFIG, INDEX, SPLIT] {
        let mut fixture = ParentFixture::new();
        fixture.stage();
        let path = fixture.dpo.dir.path().join(name);
        fs::remove_file(&path).unwrap();
        let created =
            super::bounded_output(Command::new("mkfifo").arg(&path), Duration::from_secs(5))
                .expect("create writerless FIFO");
        assert_passed(created);
        fixture.rejects("expected a regular file");
    }
}

#[cfg(unix)]
#[test]
fn deadline_terminates_a_slow_child_instead_of_accepting_its_exit() {
    use std::{
        io::ErrorKind,
        process::Command,
        time::{Duration, Instant},
    };

    // A finite delay also bounds the negative control if the timeout is removed.
    let start = Instant::now();
    let error = super::bounded_output(Command::new("sleep").arg("10"), Duration::from_millis(200))
        .expect_err("a slow child must exceed the deadline");
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    assert!(error.to_string().contains("timed out"));
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "waited for normal exit"
    );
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
    let mut bytes = weight_bytes(16 * 1024);
    fixture.index["artifacts"][1] = fixture.weight_entry(&bytes);
    fixture.pin_index();
    assert_passed(fixture.run(None));
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(fixture.dpo.dir.path().join(WEIGHTS), bytes).unwrap();
    fixture.rejects("adapter weights SHA-256");
}

#[test]
fn rejects_resealed_invalid_tensor_structure_and_lora_pairs() {
    let mut fixture = ParentFixture::new();
    fixture.stage();
    let a = r#""q.lora_A.weight":{"dtype":"F32","shape":[2,1],"data_offsets":[0,8]}"#;
    let b = r#""q.lora_B.weight":{"dtype":"F32","shape":[1,2],"data_offsets":[8,16]}"#;
    for (fields, payload_size, error) in [
        (format!("{a},{a},{b}"), 16, "metadata or offsets"),
        (
            format!("{a},{}", b.replace("[8,16]", "[6,14]")),
            16,
            "metadata or offsets",
        ),
        (
            format!("{a},{}", b.replace("[8,16]", "[9,17]")),
            17,
            "metadata or offsets",
        ),
        (format!("{a},{b}"), 17, "payload length"),
        (format!("{a},{b}"), 15, "payload length"),
        (
            format!("{a},{}", b.replace("[1,2]", "[2,1]")),
            16,
            "shape or rank",
        ),
        (
            format!("{a},{}", b.replace("F32", "I32")),
            16,
            "matrix dtype",
        ),
        (
            format!("{a},{}", b.replace("F32", "F16").replace("[1,2]", "[2,2]")),
            16,
            "matrix dtype",
        ),
        (a.to_owned(), 8, "unpaired"),
        (b.replace("[8,16]", "[0,8]"), 8, "unpaired"),
        (String::new(), 0, "no LoRA tensors"),
        (a.replace("lora_A", "other"), 8, "unsupported tensor"),
    ] {
        let header = format!("{{{fields}}}");
        let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
        bytes.extend_from_slice(header.as_bytes());
        bytes.resize(bytes.len() + payload_size, 0);
        fixture.index["artifacts"][1] = fixture.weight_entry(&bytes);
        fixture.pin_index();
        fixture.rejects(error);
    }
}

#[test]
fn rejects_invalid_tensor_header_prefixes() {
    let mut fixture = ParentFixture::new();
    fixture.stage();
    for (bytes, error) in [
        (&b"short"[..], "header prefix"),
        (&u64::MAX.to_le_bytes(), "header length"),
    ] {
        fixture.index["artifacts"][1] = fixture.weight_entry(bytes);
        fixture.pin_index();
        fixture.rejects(error);
    }
}

#[test]
fn enforces_the_pinned_adapter_rank() {
    let mut fixture = ParentFixture::new();
    for (rank, expected) in [
        (1, "matrix shape or rank"),
        (0, "positive uniform LoRA rank"),
    ] {
        fixture.config["r"] = json!(rank);
        fixture.stage();
        fixture.rejects(expected);
    }
    fixture.config["r"] = json!(2);
    fixture.config["rank_pattern"] = json!({"q_proj": 3});
    fixture.stage();
    fixture.rejects("positive uniform LoRA rank");
}

#[test]
fn rejects_dora_config_with_valid_linear_lora_weights() {
    let mut fixture = ParentFixture::new();
    fixture.config["use_dora"] = json!(true);
    fixture.stage();
    fixture.rejects("DoRA requires magnitude tensors");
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
