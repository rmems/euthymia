use super::*;

fn frozen_manifest(f: &Fixture, row: &str) -> serde_json::Value {
    json!({
        "schema_version":"agoge.split-manifest.v1", "source":{"dataset_version":"fixture-1"},
        "splits": {
            "train": {
                "path": "splits/train.jsonl", "record_count": 1,
                "sha256": f.manifest["train"]["sha256"]
            },
            "validation": {
                "path": "splits/validation.jsonl", "record_count": 1,
                "sha256": f.manifest["validation"]["sha256"]
            },
            "held_out": {
                "path": "splits/held_out.jsonl", "record_count": 1, "sha256": sha(row.as_bytes())
            }
        }
    })
}

#[test]
fn requires_the_reviewed_native_split_and_checks_its_internal_holdout() {
    let mut f = Fixture::new();
    f.write_pinned_inputs();
    let root = f.dir.path();
    let row = json!({"canonical_id":"held-out", "lineage_id":"extra", "text":"internal test"})
        .to_string();
    fs::create_dir(root.join("splits")).unwrap();
    fs::write(root.join("splits/held_out.jsonl"), &row).unwrap();
    let mut split = frozen_manifest(&f, &row);
    let run = |split: &serde_json::Value, pin: Option<&str>| {
        let bytes = split.to_string();
        fs::write(root.join("split_manifest.json"), &bytes).unwrap();
        Command::new(VERIFIER)
            .current_dir(root)
            .args(Fixture::handoff_args(&f.write_manifest()))
            .args([
                "--print-partition-pins",
                "--split-manifest",
                "split_manifest.json",
                "--split-manifest-sha256",
                pin.unwrap_or(&sha(bytes.as_bytes())),
            ])
            .output()
            .unwrap()
    };
    let membership = fs::read(root.join("membership.json")).unwrap();
    assert_rejected(run(&split, Some(&"0".repeat(64))), "SHA-256");
    assert_rejected(run(&split, None), "shares canonical_id");
    let malformed = format!("{row}\n\u{a0}\n");
    fs::write(root.join("splits/held_out.jsonl"), &malformed).unwrap();
    split["splits"]["held_out"]["sha256"] = json!(sha(malformed.as_bytes()));
    assert_rejected(run(&split, None), "Agoge internal held_out line 2");
    split["splits"]["held_out"]["path"] = json!("../membership.json");
    assert_rejected(run(&split, None), "canonical Agoge frozen split layout");
    split["splits"]["validation"]["sha256"] = json!("1".repeat(64));
    assert_rejected(run(&split, None), "release version and partitions");
    assert_eq!(membership, fs::read(root.join("membership.json")).unwrap());
}

#[cfg(unix)]
#[test]
#[ignore = "requires Agoge's POSIX frozen split loader and local training packages"]
fn native_lora_and_qlora_receive_the_reviewed_frozen_split() {
    let mut f = Fixture::new();
    f.write_pinned_inputs();
    let mut command = python(&f);
    with_verifier_path(&mut command, VERIFIER);
    success(
        command
            .arg(Path::new(CRATE).join("tests/sft_gate/commands.py"))
            .args(Fixture::handoff_args(&f.write_manifest()))
            .output()
            .unwrap(),
    );
}
