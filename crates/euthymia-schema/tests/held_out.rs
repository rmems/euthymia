use std::{
    fs,
    process::{Command, Output},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BENCHMARK_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
// Agoge's Python canonical_json_bytes over {"text": COMPLEX_TEXT}.
const COMPLEX_TEXT_SHA: &str = "95c2f2c47db04b7b11d3043621d3499802745b3f4246f7b81af3c08b74246649";
const COMPLEX_TEXT: &str = "  Caf\u{e9} \u{2615}\n\"Tile\"\t\\\x01\r\x7f  ";

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn row(canonical_id: &str, text: &str) -> Value {
    json!({
        "canonical_id": canonical_id,
        "lineage_id": format!("{canonical_id}-lineage"),
        "text": text
    })
}

fn jsonl(rows: &[Value]) -> Vec<u8> {
    let lines: Vec<_> = rows.iter().map(Value::to_string).collect();
    (lines.join("\n") + "\n").into_bytes()
}

fn manifest() -> Value {
    json!({
        "schema_version": "euthymia.benchmark-membership.v1",
        "benchmark_sha256": BENCHMARK_SHA,
        "members": [{
            "canonical_id": "held-tile",
            "lineage_id": "held-story",
            "group_id": "held-group",
            "content_sha256": COMPLEX_TEXT_SHA
        }]
    })
}

struct Fixture {
    dir: tempfile::TempDir,
    membership_pin: String,
    train_pin: String,
    validation_pin: String,
}

impl Fixture {
    fn new(benchmark: &Value, train: &[u8], validation: &[u8]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let membership = serde_json::to_vec(benchmark).unwrap();
        fs::write(dir.path().join("benchmark.json"), &membership).unwrap();
        fs::write(dir.path().join("train.jsonl"), train).unwrap();
        fs::write(dir.path().join("validation.jsonl"), validation).unwrap();
        Self {
            dir,
            membership_pin: sha256(&membership),
            train_pin: sha256(train),
            validation_pin: sha256(validation),
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_euthymia-check-held-out"));
        command.current_dir(self.dir.path()).args([
            "--benchmark-membership",
            "benchmark.json",
            "--benchmark-membership-sha256",
            &self.membership_pin,
            "--train",
            "train.jsonl",
            "--train-sha256",
            &self.train_pin,
            "--validation",
            "validation.jsonl",
            "--validation-sha256",
            &self.validation_pin,
        ]);
        command
    }

    fn run(&self) -> Output {
        self.command()
            .args(["--benchmark-sha256", BENCHMARK_SHA])
            .output()
            .unwrap()
    }
}

fn clean_train() -> Vec<u8> {
    jsonl(&[row("train-row", "A fictional card sorting puzzle.")])
}

fn clean_validation() -> Vec<u8> {
    jsonl(&[row("validation-row", "A fictional paper folding puzzle.")])
}

fn failure(output: Output, expected: &[&str]) -> String {
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    for message in expected {
        assert!(error.contains(message), "missing {message:?} in {error:?}");
    }
    error
}

#[test]
fn accepts_disjoint_data_without_writing_to_the_fixture() {
    let fixture = Fixture::new(&manifest(), &clean_train(), &clean_validation());
    let paths = ["benchmark.json", "train.jsonl", "validation.jsonl"]
        .map(|filename| fixture.dir.path().join(filename));
    let before = paths.each_ref().map(|path| fs::read(path).unwrap());
    let output = fixture.run();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(paths.map(|path| fs::read(path).unwrap()), before);
    assert_eq!(fs::read_dir(fixture.dir.path()).unwrap().count(), 3);
}

#[test]
fn names_a_single_canonical_id_conflict() {
    let train = jsonl(&[row("held-tile", "Different text.")]);
    let fixture = Fixture::new(&manifest(), &train, &clean_validation());
    let error = failure(fixture.run(), &["shares canonical_id \"held-tile\""]);
    assert!(!error.contains("Different text."));
}

#[test]
fn catches_agoge_content_hash_in_validation_despite_different_metadata() {
    let mut validation = row("renamed-tile", COMPLEX_TEXT);
    validation["release_note"] = json!({"source": "fictional"});
    let fixture = Fixture::new(&manifest(), &clean_train(), &jsonl(&[validation]));
    let error = failure(
        fixture.run(),
        &[
            "renamed-tile",
            "held-tile",
            "content_sha256",
            COMPLEX_TEXT_SHA,
        ],
    );
    assert!(!error.contains("Caf"));
}

#[test]
fn finds_lineage_and_group_edges_at_the_boundary_of_a_transitive_chain() {
    let mut train = row("group-bridge", "First invented story.");
    train["group_id"] = json!("held-group");
    let mut validation = row("validation-bridge", "Second invented story.");
    validation["lineage_id"] = json!("held-story");
    validation["group_id"] = json!("held-group");
    let fixture = Fixture::new(&manifest(), &jsonl(&[train]), &jsonl(&[validation]));
    failure(
        fixture.run(),
        &[
            "group-bridge",
            "validation-bridge",
            "shares lineage_id \"held-story\"",
            "shares group_id \"held-group\"",
        ],
    );
}

#[test]
fn rejects_missing_unreadable_or_unpinned_benchmark_membership() {
    let mut fixture = Fixture::new(&manifest(), &clean_train(), &clean_validation());
    failure(fixture.command().output().unwrap(), &["--benchmark-sha256"]);
    failure(
        fixture
            .command()
            .args(["--benchmark-sha256", "not-a-pin"])
            .output()
            .unwrap(),
        &["benchmark requires a lowercase SHA-256 pin"],
    );
    failure(
        fixture
            .command()
            .args(["--benchmark-sha256", OTHER_SHA])
            .output()
            .unwrap(),
        &["references a different benchmark SHA-256"],
    );
    fixture.membership_pin = OTHER_SHA.to_string();
    failure(
        fixture.run(),
        &["benchmark membership SHA-256 does not match"],
    );
    fs::remove_file(fixture.dir.path().join("benchmark.json")).unwrap();
    failure(fixture.run(), &["read benchmark membership"]);
}

#[test]
fn rejects_digest_mismatches_and_malformed_training_membership() {
    let mut fixture = Fixture::new(&manifest(), &clean_train(), &clean_validation());
    fixture.train_pin = OTHER_SHA.to_string();
    failure(fixture.run(), &["train SHA-256 does not match"]);
    fixture.train_pin = sha256(&clean_train());
    fixture.validation_pin = OTHER_SHA.to_string();
    failure(fixture.run(), &["validation SHA-256 does not match"]);
    let malformed = br#"{"canonical_id":"id","text":"omitted lineage"}"#;
    let fixture = Fixture::new(&manifest(), malformed, &clean_validation());
    let error = failure(fixture.run(), &["train line 1", "lineage_id"]);
    assert!(!error.contains("omitted lineage"));

    let mut ambiguous = row("train-row", "A fictional scorecard.");
    ambiguous["messages"] = Value::Null;
    let fixture = Fixture::new(&manifest(), &jsonl(&[ambiguous]), &clean_validation());
    failure(fixture.run(), &["sole training representation"]);
}

#[test]
fn rejects_empty_membership_or_text_in_a_benchmark_manifest() {
    let mut empty = manifest();
    empty["members"] = json!([]);
    let fixture = Fixture::new(&empty, &clean_train(), &clean_validation());
    failure(fixture.run(), &["benchmark membership contains no members"]);

    let mut embedded = manifest();
    embedded["members"][0]["text"] = json!("fictional benchmark payload");
    let fixture = Fixture::new(&embedded, &clean_train(), &clean_validation());
    let error = failure(fixture.run(), &["invalid benchmark membership JSON"]);
    assert!(!error.contains("fictional benchmark payload"));

    let fixture = Fixture::new(&manifest(), &clean_train(), b"\n");
    failure(fixture.run(), &["validation membership contains no rows"]);
}

#[test]
fn reports_a_bounded_sample_for_high_overlap() {
    let mut benchmark = manifest();
    benchmark["members"] = json!(
        (0..80)
            .map(|number| json!({
                "canonical_id": format!("held-{number}"),
                "lineage_id": "held-story",
                "group_id": "held-group",
                "content_sha256": COMPLEX_TEXT_SHA
            }))
            .collect::<Vec<_>>()
    );
    let train: Vec<_> = (0..100)
        .map(|number| {
            let mut record = row(&format!("train-{number}"), "Fictional training-only text.");
            record["group_id"] = json!("held-group");
            record
        })
        .collect();
    let mut fixture = Fixture::new(&benchmark, &jsonl(&train), &clean_validation());
    let error = failure(fixture.run(), &["held-out benchmark overlap"]);
    assert!(
        error.len() < 4096,
        "overlap report had {} bytes",
        error.len()
    );
    for expected in [
        "train-0",
        "held-0",
        "92 additional matches omitted",
        "76 additional held-out IDs omitted",
    ] {
        assert!(error.contains(expected), "missing {expected:?}");
    }
    assert!(!error.contains("Fictional training-only text."));
    assert!(!error.contains("train-99"));
    assert!(!error.contains("held-79"));

    fixture.validation_pin = OTHER_SHA.to_string();
    let error = failure(fixture.run(), &["validation SHA-256 does not match"]);
    assert!(!error.contains("held-out benchmark overlap"));
}

#[test]
fn rejects_a_non_json_whitespace_line_in_a_pinned_partition() {
    let mut train = clean_train();
    train.extend_from_slice("\u{a0}\n".as_bytes());
    let fixture = Fixture::new(&manifest(), &train, &clean_validation());
    failure(fixture.run(), &["train line 2", "expected a JSON object"]);
}

#[test]
fn rejects_positional_benchmark_manifest_and_member() {
    let mut member_array = manifest();
    member_array["members"][0] = json!(["held-tile", "held-story", "held-group", COMPLEX_TEXT_SHA]);
    let root_array = json!([
        "euthymia.benchmark-membership.v1",
        BENCHMARK_SHA,
        manifest()["members"]
    ]);
    for benchmark in [root_array, member_array] {
        let fixture = Fixture::new(&benchmark, &clean_train(), &clean_validation());
        failure(fixture.run(), &["invalid benchmark membership JSON"]);
    }
}

#[test]
fn accepts_json_whitespace_as_pinned_blank_lines() {
    let mut train = b" \t\r\n".to_vec();
    train.extend(clean_train());
    let fixture = Fixture::new(&manifest(), &train, &clean_validation());
    assert!(fixture.run().status.success());
}

#[test]
fn caps_the_length_of_reported_identities() {
    let mut benchmark = manifest();
    let long_id = "\u{e9}".repeat(2048);
    benchmark["members"][0]["canonical_id"] = json!(long_id);
    let train = jsonl(&[row(&long_id, "Fictional training text.")]);
    let fixture = Fixture::new(&benchmark, &train, &clean_validation());
    let error = failure(fixture.run(), &["shares canonical_id"]);
    assert!(
        error.len() < 1024,
        "overlap report had {} bytes",
        error.len()
    );
    assert!(!error.contains(&long_id));
}

#[test]
fn rejects_duplicate_member_fields() {
    let mut fixture = Fixture::new(&manifest(), &clean_train(), &clean_validation());
    let duplicate = serde_json::to_string(&manifest()).unwrap().replace(
        r#""canonical_id":"held-tile""#,
        r#""canonical_id":"held-tile","canonical_id":"duplicate""#,
    );
    let membership = fixture.dir.path().join("benchmark.json");
    fs::write(membership, &duplicate).unwrap();
    fixture.membership_pin = sha256(duplicate.as_bytes());
    failure(fixture.run(), &["invalid benchmark membership JSON"]);
}

#[test]
fn verifies_the_pin_before_reporting_a_malformed_partition_row() {
    let mut train = clean_train();
    train.extend_from_slice(b"{\n");
    // Span several reader chunks without another newline after the bad row.
    train.resize(train.len() + 1024 * 1024, b'x');
    let fixture = Fixture::new(&manifest(), &train, &clean_validation());
    failure(fixture.run(), &["train line 2", "expected a JSON object"]);

    *train.last_mut().unwrap() = b'y';
    fs::write(fixture.dir.path().join("train.jsonl"), &train).unwrap();
    let error = failure(fixture.run(), &["train SHA-256 does not match"]);
    assert!(!error.contains("train line 2"));
}

#[test]
fn includes_invalid_utf8_bytes_in_the_partition_pin() {
    let mut validation = clean_validation();
    validation.extend_from_slice(b"\xff\n");
    let mut fixture = Fixture::new(&manifest(), &clean_train(), &validation);

    let original_pin = fixture.validation_pin.clone();
    fixture.validation_pin = OTHER_SHA.to_string();
    let error = failure(fixture.run(), &["validation SHA-256 does not match"]);
    assert!(!error.contains("validation line 2"));

    fixture.validation_pin = original_pin;
    failure(fixture.run(), &["validation line 2", "UTF-8"]);
}
