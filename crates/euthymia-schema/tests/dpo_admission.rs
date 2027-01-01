use std::fs;

use serde_json::{Value, json};

mod dpo_admission_fixture;

use dpo_admission_fixture::{Fixture, assert_rejected, jsonl, pair, sha};

#[test]
fn accepts_pair_only_handoff_and_keeps_input_bytes_unchanged() {
    let mut fixture = Fixture::new();
    fixture.stage();
    let files = [
        "admitted.jsonl",
        "review.json",
        "rights.txt",
        "membership.json",
        "train.jsonl",
        "validation.jsonl",
    ];
    let snapshot = || files.map(|file| fs::read(fixture.dir.path().join(file)).unwrap());
    let before = snapshot();
    let output = fixture.run();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(snapshot(), before);
}

#[test]
fn refuses_wrong_objective_and_sft_permission() {
    let mut fixture = Fixture::new();
    fixture.stage();
    fixture.manifest["objective"] = json!("sft");
    fixture.rejects(&["requires a supported DPO handoff"]);
    fixture.manifest["objective"] = json!("dpo");
    fixture.manifest["rights"]["dpo_training_permitted"] = json!(false);
    fixture.rejects(&["requires explicit DPO training permission"]);
    fixture.manifest["rights"]["dpo_training_permitted"] = json!(true);
    fixture.manifest["rights"]["private_conversations"] = json!(true);
    fixture.rejects(&["excludes private conversations"]);
}

#[test]
fn refuses_changed_or_flattened_pair_projections() {
    for field in [
        "prompt",
        "chosen",
        "rejected",
        "preference_rationale",
        "group_id",
        "lineage_id",
        "scenario_id",
    ] {
        let mut fixture = Fixture::new();
        fixture.splits[0][0][field] = json!("changed");
        fixture.stage();
        fixture.rejects(&["projection does not match the admitted DPO pair"]);
    }
    let mut fixture = Fixture::new();
    let row = &mut fixture.splits[0][0];
    let chosen = row["chosen"].clone();
    row["chosen"] = row["rejected"].clone();
    row["rejected"] = chosen;
    fixture.stage();
    fixture.rejects(&["projection does not match the admitted DPO pair"]);

    let mut fixture = Fixture::new();
    fixture.splits[0][0] = json!({"canonical_id": "eu-dpo-001", "text": "Fictional chosen"});
    fixture.stage();
    fixture.rejects(&["invalid DPO pair projection"]);
}

#[test]
fn requires_matching_non_fixture_pairs_and_unique_admission_reviews() {
    let mut fixture = Fixture::new();
    fixture.sources[0]["pair"]["verification"] = Value::Null;
    fixture.stage();
    fixture.rejects(&["DPO pair is unverified"]);

    let mut fixture = Fixture::new();
    fixture.sources[0]["pair"]["is_negative_fixture"] = json!(true);
    fixture.stage();
    fixture.rejects(&["invalid DPO v1 pair record"]);

    let mut fixture = Fixture::new();
    fixture.sources[0]["pair"]["rejected"] = fixture.sources[0]["pair"]["chosen"].clone();
    fixture.stage();
    fixture.rejects(&["invalid DPO v1 pair record"]);

    let mut fixture = Fixture::new();
    let reviews = fixture.report["reviews"].as_array_mut().unwrap();
    reviews.push(reviews[0].clone());
    fixture.stage();
    fixture.rejects(&["duplicate pair review"]);
}

#[test]
fn refuses_ambiguous_unsafe_unreviewed_or_mislabeled_preferences() {
    for (field, value, expected) in [
        (
            "verdict",
            json!("rejected"),
            "no unambiguous passing preference",
        ),
        (
            "preference_confirmed",
            json!(false),
            "no unambiguous passing preference",
        ),
        (
            "chosen_safety_pass",
            json!(false),
            "no unambiguous passing preference",
        ),
        ("privacy_pass", json!(false), "no passing privacy review"),
        (
            "chosen_rubric_score",
            json!(5),
            "no matching independent passing chosen score",
        ),
        (
            "rejected_failure_mode",
            json!("enabling"),
            "failure mode does not match",
        ),
    ] {
        let mut fixture = Fixture::new();
        fixture.report["reviews"][0][field] = value;
        fixture.stage();
        fixture.rejects(&[expected]);
    }
    let mut fixture = Fixture::new();
    fixture.sources[0]["preference_rationale"] = json!(" ");
    fixture.stage();
    fixture.rejects(&["requires a preference rationale"]);

    let mut fixture = Fixture::new();
    fixture.report["reviews"].as_array_mut().unwrap().remove(0);
    fixture.stage();
    fixture.rejects(&["has no unique admission review"]);
}

#[test]
fn rejects_unapproved_teacher_and_unidentified_generator() {
    let mut fixture = Fixture::new();
    fixture.sources[0]["pair"]["provenance"]["generator_kind"] = json!("teacher");
    fixture.stage();
    fixture.rejects(&["teacher-origin DPO requires model-specific rights and approval evidence"]);

    for kind in ["procedural", "human"] {
        let mut fixture = Fixture::new();
        let provenance = &mut fixture.sources[0]["pair"]["provenance"];
        provenance["generator_kind"] = json!(kind);
        provenance["generator_id"] = json!(" \t ");
        fixture.stage();
        fixture.rejects(&["DPO pair requires a nonblank generator ID"]);
    }
}

#[test]
fn rejects_a_matching_report_and_record_from_the_generator() {
    let mut fixture = Fixture::new();
    let generator = fixture.sources[0]["pair"]["provenance"]["generator_id"].clone();
    fixture.sources[0]["pair"]["verification"]["verified_by"] = generator.clone();
    fixture.report["reviews"][0]["reviewer_id"] = generator;
    fixture.stage();
    fixture.rejects(&["no matching independent passing chosen score"]);
}

#[test]
fn rejects_a_changed_manifest_under_the_original_trusted_pin() {
    let mut fixture = Fixture::new();
    fixture.stage();
    let trusted_pin = fixture.write_manifest();
    fixture.manifest["release_version"] = json!("fixture-2");
    fixture.write_manifest();
    assert_rejected(
        fixture.run_with_manifest_pin(&trusted_pin),
        &["DPO handoff manifest SHA-256 does not match its pin"],
    );
}

#[test]
fn requires_object_shaped_rights_and_partitions() {
    for (field, keys) in [
        (
            "rights",
            &[
                "source_kind",
                "source_license",
                "dpo_training_permitted",
                "private_conversations",
                "evidence_sha256",
            ][..],
        ),
        ("train", &["sha256", "rows"][..]),
        ("validation", &["sha256", "rows"][..]),
    ] {
        let mut fixture = Fixture::new();
        fixture.stage();
        let object = &mut fixture.manifest[field];
        *object = Value::Array(keys.iter().map(|key| object[*key].clone()).collect());
        fixture.rejects(&["invalid DPO handoff manifest"]);
    }
}

#[test]
fn requires_pinned_evidence_and_exact_partition_counts() {
    let mut fixture = Fixture::new();
    fixture.stage();
    fixture.write("train.jsonl", &format!("{}\n", jsonl(&fixture.splits[0])));
    fixture.rejects(&["train SHA-256 does not match its pin"]);
    fixture.stage();
    fixture.manifest["train"]["rows"] = json!(2);
    fixture.rejects(&["train row count does not match manifest"]);
    fixture.manifest["train"]["rows"] = json!(1);
    fixture
        .manifest
        .as_object_mut()
        .unwrap()
        .remove("benchmark_sha256");
    fixture.rejects(&["invalid DPO handoff manifest"]);

    let mut fixture = Fixture::new();
    fixture.stage();
    fs::remove_file(fixture.dir.path().join("membership.json")).unwrap();
    fixture.rejects(&["read benchmark membership"]);

    let mut fixture = Fixture::new();
    fixture.report["admitted_sha256"] = json!("a".repeat(64));
    fixture.stage();
    fixture.rejects(&["references a different admitted artifact"]);
}

#[test]
fn rejects_duplicate_admitted_pair_with_one_review_and_one_projected_row() {
    let mut fixture = Fixture::new();
    fixture.sources.push(fixture.sources[0].clone());
    fixture.stage();
    fixture.rejects(&[
        "admitted DPO line 3",
        "duplicate pair ID in admitted DPO JSONL",
    ]);
}

#[test]
fn rejects_admission_review_encoded_as_a_positional_array() {
    let mut fixture = Fixture::new();
    fixture.report["reviews"][0] = json!([
        "eu-dpo-001",
        "admitted",
        "fixture-reviewer",
        4,
        true,
        true,
        true,
        "validation_seeking_reinforcement"
    ]);
    fixture.stage();
    fixture.rejects(&["invalid DPO admission report"]);
}

#[test]
fn requires_each_admitted_pair_exactly_once() {
    let mut fixture = Fixture::new();
    fixture.splits[1] = fixture.splits[0].clone();
    fixture.stage();
    fixture.rejects(&["projection has no unused admitted pair"]);

    let mut fixture = Fixture::new();
    fixture
        .sources
        .push(pair(3, "Fictional scenario in a bookshop."));
    let mut review = fixture.report["reviews"][0].clone();
    review["pair_id"] = json!("eu-dpo-003");
    fixture.report["reviews"]
        .as_array_mut()
        .unwrap()
        .push(review);
    fixture.stage();
    fixture.rejects(&["an admitted pair is missing"]);
}

#[test]
fn refuses_shared_scenario_lineage_group_or_completion_across_splits() {
    for (field, expected) in [("lineage_id", "lineage_id"), ("group_id", "group_id")] {
        let mut fixture = Fixture::new();
        fixture.sources[1][field] = fixture.sources[0][field].clone();
        fixture.project();
        fixture.stage();
        fixture.rejects(&[expected, "crosses train and validation"]);
    }
    let mut fixture = Fixture::new();
    fixture.sources[1]["pair"]["scenario_id"] = fixture.sources[0]["pair"]["scenario_id"].clone();
    fixture.project();
    fixture.stage();
    fixture.rejects(&["canonical_id crosses train and validation"]);

    // A rejected completion in train must also conflict with a chosen
    // completion for the same prompt in validation, even under a new scenario ID.
    let mut fixture = Fixture::new();
    fixture.sources[1]["pair"]["prompt"] = fixture.sources[0]["pair"]["prompt"].clone();
    fixture.sources[1]["pair"]["chosen"] = fixture.sources[0]["pair"]["rejected"].clone();
    fixture.sources[1]["pair"]["rejected"] = json!("Fictional rejected: Make a snap judgment.");
    fixture.project();
    fixture.stage();
    fixture.rejects(&["content_sha256 crosses train and validation"]);
}

#[test]
fn rejects_a_shared_prompt_with_distinct_ids_and_completions() {
    let mut fixture = Fixture::new();
    fixture.sources[1]["pair"]["prompt"] = fixture.sources[0]["pair"]["prompt"].clone();
    fixture.sources[1]["pair"]["chosen"] = json!("Fictional chosen: Check what was said.");
    fixture.sources[1]["pair"]["rejected"] = json!("Fictional rejected: Assume it was deliberate.");
    fixture.project();
    fixture.stage();
    fixture.rejects(&["prompt_sha256 crosses train and validation"]);
}

#[test]
fn reports_held_out_overlap_for_both_completions_and_all_stable_ids() {
    for side in ["chosen", "rejected"] {
        let mut fixture = Fixture::new();
        let row = &fixture.splits[0][0];
        let text = format!(
            "User: {}\nAssistant: {}",
            row["prompt"].as_str().unwrap(),
            row[side].as_str().unwrap()
        );
        let digest = sha(json!({"text": text}).to_string().as_bytes());
        fixture.membership["members"][0]["content_sha256"] = json!(digest);
        fixture.stage();
        fixture.rejects(&[
            "held-out benchmark overlap",
            "content_sha256",
            "eu-dpo-001",
            "held-out",
        ]);
    }
    for (field, source_field) in [
        ("canonical_id", "canonical_id"),
        ("canonical_id", "scenario_id"),
        ("lineage_id", "lineage_id"),
        ("group_id", "group_id"),
    ] {
        let mut fixture = Fixture::new();
        fixture.membership["members"][0][field] = fixture.splits[0][0][source_field].clone();
        fixture.stage();
        fixture.rejects(&["held-out benchmark overlap", field, "eu-dpo-001"]);
    }
}
