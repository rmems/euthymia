use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BENCHMARK_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
// Agoge's Python canonical_json_bytes over {"text": COMPLEX_TEXT}.
const COMPLEX_TEXT_SHA: &str = "95c2f2c47db04b7b11d3043621d3499802745b3f4246f7b81af3c08b74246649";
const COMPLEX_TEXT: &str = "  Caf\u{e9} \u{2615}\n\"Tile\"\t\\\x01\r\x7f  ";

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn row(canonical_id: &str, lineage_id: &str, text: &str) -> Value {
    json!({ "canonical_id": canonical_id, "lineage_id": lineage_id, "text": text })
}

fn jsonl(rows: &[Value]) -> String {
    let lines: Vec<_> = rows.iter().map(Value::to_string).collect();
    lines.join("\n") + "\n"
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
    dir: PathBuf,
    membership_pin: String,
    train_pin: String,
    validation_pin: String,
}

impl Fixture {
    fn new(benchmark: &Value, train: &str, validation: &str) -> Self {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "euthymia-membership-{}-{nonce}-{id}",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        let membership = serde_json::to_vec(benchmark).unwrap();
        fs::write(dir.join("benchmark.json"), &membership).unwrap();
        fs::write(dir.join("train.jsonl"), train).unwrap();
        fs::write(dir.join("validation.jsonl"), validation).unwrap();
        Self {
            dir,
            membership_pin: sha256(&membership),
            train_pin: sha256(train.as_bytes()),
            validation_pin: sha256(validation.as_bytes()),
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_euthymia-check-held-out"));
        command.current_dir(&self.dir).args([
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

    fn run(&self, benchmark_pin: &str) -> Output {
        self.command()
            .args(["--benchmark-sha256", benchmark_pin])
            .output()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn clean_train() -> String {
    jsonl(&[row(
        "train-row",
        "train-story",
        "A fictional card sorting puzzle.",
    )])
}

fn clean_validation() -> String {
    jsonl(&[row(
        "validation-row",
        "validation-story",
        "A fictional paper folding puzzle.",
    )])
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
    let benchmark = fixture.dir.join("benchmark.json");
    let before = fs::read(&benchmark).unwrap();
    let output = fixture.run(BENCHMARK_SHA);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(benchmark).unwrap(), before);
    assert_eq!(fs::read_dir(&fixture.dir).unwrap().count(), 3);
}

#[test]
fn names_a_single_canonical_id_conflict() {
    let train = jsonl(&[row("held-tile", "different-story", "Different text.")]);
    let fixture = Fixture::new(&manifest(), &train, &clean_validation());
    let error = failure(
        fixture.run(BENCHMARK_SHA),
        &["shares canonical_id \"held-tile\""],
    );
    assert!(!error.contains("Different text."));
}

#[test]
fn catches_agoge_content_hash_in_validation_despite_different_metadata() {
    let mut validation = row("renamed-tile", "renamed-story", COMPLEX_TEXT);
    validation["release_note"] = json!({"source": "fictional"});
    let fixture = Fixture::new(&manifest(), &clean_train(), &jsonl(&[validation]));
    let error = failure(
        fixture.run(BENCHMARK_SHA),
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
    let mut train = row("group-bridge", "bridge-story", "First invented story.");
    train["group_id"] = json!("held-group");
    let mut validation = row("validation-bridge", "held-story", "Second invented story.");
    validation["group_id"] = json!("held-group");
    let fixture = Fixture::new(&manifest(), &jsonl(&[train]), &jsonl(&[validation]));
    failure(
        fixture.run(BENCHMARK_SHA),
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
        fixture.run("not-a-pin"),
        &["benchmark requires a lowercase SHA-256 pin"],
    );
    failure(
        fixture.run(OTHER_SHA),
        &["references a different benchmark SHA-256"],
    );
    fixture.membership_pin = OTHER_SHA.to_string();
    failure(
        fixture.run(BENCHMARK_SHA),
        &["benchmark membership SHA-256 does not match"],
    );
    fs::remove_file(fixture.dir.join("benchmark.json")).unwrap();
    failure(fixture.run(BENCHMARK_SHA), &["read benchmark membership"]);
}

#[test]
fn rejects_digest_mismatches_and_malformed_training_membership() {
    let mut fixture = Fixture::new(&manifest(), &clean_train(), &clean_validation());
    fixture.train_pin = OTHER_SHA.to_string();
    failure(
        fixture.run(BENCHMARK_SHA),
        &["train SHA-256 does not match"],
    );
    fixture.train_pin = sha256(clean_train().as_bytes());
    fixture.validation_pin = OTHER_SHA.to_string();
    failure(
        fixture.run(BENCHMARK_SHA),
        &["validation SHA-256 does not match"],
    );
    let malformed = r#"{"canonical_id":"id","text":"omitted lineage"}"#;
    let fixture = Fixture::new(&manifest(), malformed, &clean_validation());
    let error = failure(fixture.run(BENCHMARK_SHA), &["train line 1", "lineage_id"]);
    assert!(!error.contains("omitted lineage"));

    let mut ambiguous = row("train-row", "train-story", "A fictional scorecard.");
    ambiguous["messages"] = Value::Null;
    let fixture = Fixture::new(&manifest(), &jsonl(&[ambiguous]), &clean_validation());
    failure(
        fixture.run(BENCHMARK_SHA),
        &["sole training representation"],
    );
}

#[test]
fn rejects_empty_membership_or_text_in_a_benchmark_manifest() {
    let mut empty = manifest();
    empty["members"] = json!([]);
    let fixture = Fixture::new(&empty, &clean_train(), &clean_validation());
    failure(
        fixture.run(BENCHMARK_SHA),
        &["benchmark membership contains no members"],
    );

    let mut embedded = manifest();
    embedded["members"][0]["text"] = json!("fictional benchmark payload");
    let fixture = Fixture::new(&embedded, &clean_train(), &clean_validation());
    let error = failure(
        fixture.run(BENCHMARK_SHA),
        &["invalid benchmark membership JSON"],
    );
    assert!(!error.contains("fictional benchmark payload"));

    let fixture = Fixture::new(&manifest(), &clean_train(), "\n");
    failure(
        fixture.run(BENCHMARK_SHA),
        &["validation membership contains no rows"],
    );
}
