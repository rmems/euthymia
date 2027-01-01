//! Offline identity check for a pinned Euthymia #19 membership manifest.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
    fmt::{self, Write},
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, Write as _},
    marker::PhantomData,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use serde::{
    Deserialize, Deserializer,
    de::{IgnoredAny, MapAccess, Visitor, value::MapAccessDeserializer},
};
use sha2::{Digest, Sha256};

use crate::validate::lowercase_sha256;

const VERSION: &str = "euthymia.benchmark-membership.v1";

/// The expected digest comes from trusted release metadata, independently of the file.
#[derive(Clone, Copy)]
pub struct PinnedFile<'a> {
    pub path: &'a Path,
    pub sha256: &'a str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BenchmarkManifest {
    schema_version: String,
    benchmark_sha256: String,
    members: Vec<JsonObject<BenchmarkMember>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BenchmarkMember {
    canonical_id: String,
    lineage_id: String,
    group_id: Option<String>,
    content_sha256: String,
}

#[derive(Deserialize)]
pub(crate) struct TrainingRow {
    pub(crate) canonical_id: String,
    pub(crate) lineage_id: String,
    pub(crate) group_id: Option<String>,
    pub(crate) text: String,
    #[serde(flatten)]
    pub(crate) metadata: BTreeMap<String, IgnoredAny>,
}

type Key<'a> = (&'static str, &'a str);
pub(crate) type Index<'a> = HashMap<Key<'a>, Vec<&'a str>>;

// Serde's derived struct decoder also accepts positional arrays. Require JSON objects
// and pass the original map to the struct decoder so duplicate fields still fail.
pub(crate) struct JsonObject<T>(pub(crate) T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for JsonObject<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjectVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = JsonObject<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(JsonObject)
            }
        }

        deserializer.deserialize_map(ObjectVisitor(PhantomData))
    }
}

const MAX_REPORTED_MATCHES: usize = 8;
const MAX_REPORTED_HELD_OUT_IDS: usize = 4;
const MAX_REPORTED_ID_CHARS: usize = 96;

#[derive(Default)]
pub(crate) struct Overlaps {
    count: usize,
    examples: Vec<String>,
}

impl Overlaps {
    pub(crate) fn require_disjoint(&self) -> Result<()> {
        ensure!(self.count == 0, "{self}");
        Ok(())
    }

    fn record(&mut self, canonical_id: &str, (field, value): Key<'_>, held_out_ids: &[&str]) {
        self.count += 1;
        if self.examples.len() == MAX_REPORTED_MATCHES {
            return;
        }

        let shown: Vec<_> = held_out_ids
            .iter()
            .take(MAX_REPORTED_HELD_OUT_IDS)
            .map(|id| identity_preview(id))
            .collect();
        let mut example = format!(
            "canonical_id {:?} shares {field} {:?} with held-out {shown:?}",
            identity_preview(canonical_id),
            identity_preview(value)
        );
        let omitted = held_out_ids.len() - shown.len();
        if omitted > 0 {
            write!(example, " ({omitted} additional held-out IDs omitted)")
                .expect("writing to String cannot fail");
        }
        self.examples.push(example);
    }
}

impl fmt::Display for Overlaps {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("held-out benchmark overlap:")?;
        for example in &self.examples {
            write!(formatter, "\n{example}")?;
        }
        let omitted = self.count - self.examples.len();
        if omitted > 0 {
            write!(formatter, "\n{omitted} additional matches omitted")?;
        }
        Ok(())
    }
}

fn identity_preview(id: &str) -> Cow<'_, str> {
    match id.char_indices().nth(MAX_REPORTED_ID_CHARS) {
        Some((offset, _)) => format!("{}…", &id[..offset]).into(),
        None => id.into(),
    }
}

/// Check both pinned training partitions against a pinned #19 membership manifest.
/// The manifest must name the independently frozen benchmark SHA-256.
/// This checks membership only. The caller must verify admission and permissions.
pub fn verify_disjoint(
    benchmark_membership: PinnedFile<'_>,
    benchmark_sha256: &str,
    train: PinnedFile<'_>,
    validation: PinnedFile<'_>,
) -> Result<()> {
    require_digest("train", train.sha256)?;
    require_digest("validation", validation.sha256)?;
    let manifest = load_benchmark_manifest(benchmark_membership, benchmark_sha256)?;
    let index = manifest.index()?;

    let mut overlaps = Overlaps::default();
    check_partition("train", train, &index, &mut overlaps)?;
    check_partition("validation", validation, &index, &mut overlaps)?;
    overlaps.require_disjoint()
}

pub(crate) fn load_benchmark_manifest(
    pinned: PinnedFile<'_>,
    benchmark_sha256: &str,
) -> Result<BenchmarkManifest> {
    require_digest("benchmark", benchmark_sha256)?;
    let bytes = read_pinned("benchmark membership", pinned)?;
    let JsonObject(manifest): JsonObject<BenchmarkManifest> = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("invalid benchmark membership JSON"))?;
    ensure!(
        manifest.schema_version == VERSION,
        "unsupported benchmark membership schema version"
    );
    ensure!(
        manifest.benchmark_sha256 == benchmark_sha256,
        "benchmark membership references a different benchmark SHA-256"
    );
    Ok(manifest)
}

impl BenchmarkManifest {
    pub(crate) fn index(&self) -> Result<Index<'_>> {
        benchmark_index(&self.members)
    }
}

fn benchmark_index(members: &[JsonObject<BenchmarkMember>]) -> Result<Index<'_>> {
    ensure!(
        !members.is_empty(),
        "benchmark membership contains no members"
    );
    let mut index = Index::new();
    let mut canonical_ids = HashSet::new();
    for (position, JsonObject(member)) in members.iter().enumerate() {
        require_digest("benchmark member content", &member.content_sha256)?;
        let keys = member_keys(
            &member.canonical_id,
            &member.lineage_id,
            member.group_id.as_deref(),
            &member.content_sha256,
        );
        check_keys(keys).with_context(|| format!("benchmark member {}", position + 1))?;
        ensure!(
            canonical_ids.insert(&member.canonical_id),
            "duplicate benchmark canonical_id {:?}",
            member.canonical_id
        );
        for key in keys.into_iter().flatten() {
            index.entry(key).or_default().push(&member.canonical_id);
        }
    }
    Ok(index)
}

fn check_partition(
    partition: &str,
    pinned: PinnedFile<'_>,
    index: &Index<'_>,
    overlaps: &mut Overlaps,
) -> Result<()> {
    let row_count = scan_pinned_rows(
        partition,
        pinned,
        |line| {
            line.bytes()
                .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
        },
        |line| check_row(line, index, overlaps),
    )?;
    ensure!(row_count > 0, "{partition} membership contains no rows");
    Ok(())
}

pub(crate) fn read_pinned(label: &str, pinned: PinnedFile<'_>) -> Result<Vec<u8>> {
    require_digest(label, pinned.sha256)?;
    let bytes = fs::read(pinned.path).with_context(|| format!("read {label}"))?;
    check_digest(label, pinned.sha256, &Sha256::digest(&bytes)[..])?;
    Ok(bytes)
}

pub(crate) fn open_regular(path: &Path) -> Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A FIFO can otherwise block before we can inspect the opened handle.
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    #[cfg(not(unix))]
    ensure!(
        fs::symlink_metadata(path)?.is_file(),
        "expected a regular file"
    );
    let file = options.open(path)?;
    ensure!(file.metadata()?.is_file(), "expected a regular file");
    Ok(file)
}

pub(crate) fn read_pinned_artifact(label: &str, pin: PinnedFile<'_>) -> Result<Vec<u8>> {
    read_artifact(label, pin, None)
}

/// Keep large partitions off the heap and decode the exact bytes that passed the digest check.
pub(crate) fn snapshot_pinned_artifact(
    label: &str,
    pin: PinnedFile<'_>,
    max_bytes: u64,
) -> Result<File> {
    require_digest(label, pin.sha256)?;
    let source = open_regular(pin.path).with_context(|| format!("open {label}"))?;
    ensure!(
        source.metadata()?.len() <= max_bytes,
        "{label} exceeds snapshot byte limit ({max_bytes})"
    );
    let mut snapshot = tempfile::tempfile().context("create temporary partition snapshot")?;
    let digest = copy_and_hash(source, &mut snapshot, max_bytes)
        .with_context(|| format!("copy {label} to temporary snapshot"))?;
    check_digest(label, pin.sha256, &digest)?;
    snapshot.rewind().context("rewind partition snapshot")?;
    Ok(snapshot)
}

fn copy_and_hash(
    source: File,
    snapshot: &mut File,
    max_bytes: u64,
) -> Result<sha2::digest::Output<Sha256>> {
    let mut reader = BufReader::new(source);
    let mut digest = Sha256::new();
    let mut remaining = max_bytes;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            break;
        }
        // The source can grow after the metadata check. Reserve the entire chunk before writing.
        remaining = remaining
            .checked_sub(chunk.len() as u64)
            .with_context(|| format!("partition exceeds snapshot byte limit ({max_bytes})"))?;
        snapshot.write_all(chunk)?;
        digest.update(chunk);
        let count = chunk.len();
        reader.consume(count);
    }
    Ok(digest.finalize())
}

pub(crate) fn read_indexed_artifact(
    label: &str,
    pin: PinnedFile<'_>,
    size_bytes: u64,
) -> Result<Vec<u8>> {
    read_artifact(label, pin, Some(size_bytes))
}

fn read_artifact(label: &str, pin: PinnedFile<'_>, size: Option<u64>) -> Result<Vec<u8>> {
    require_digest(label, pin.sha256)?;
    let file = open_regular(pin.path).with_context(|| format!("open {label}"))?;
    // One extra byte detects an overlong file without buffering the rest.
    // Never reserve a buffer from a size claimed by the index.
    let limit = size.unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    file.take(limit)
        .read_to_end(&mut bytes)
        .with_context(|| format!("read {label}"))?;
    if let Some(expected) = size {
        ensure!(
            bytes.len() as u64 == expected,
            "{label} size does not match its index"
        );
    }
    check_digest(label, pin.sha256, &Sha256::digest(&bytes)[..])?;
    Ok(bytes)
}

pub(crate) fn scan_pinned_rows(
    label: &str,
    pinned: PinnedFile<'_>,
    is_blank: impl Fn(&str) -> bool,
    mut check_row: impl FnMut(&str) -> Result<()>,
) -> Result<usize> {
    require_digest(label, pinned.sha256)?;
    let file = File::open(pinned.path).with_context(|| format!("open {label}"))?;
    let mut reader = BufReader::new(file);
    let mut digest = Sha256::new();
    let mut line = String::new();
    let mut line_number = 0;
    let mut row_count = 0;
    while reader
        .read_line(&mut line)
        .with_context(|| format!("read {label} line {}", line_number + 1))?
        != 0
    {
        line_number += 1;
        digest.update(line.as_bytes());
        if !is_blank(&line) {
            check_row(&line).with_context(|| format!("{label} line {line_number}"))?;
            row_count += 1;
        }
        line.clear();
    }
    check_digest(label, pinned.sha256, &digest.finalize()[..])?;
    Ok(row_count)
}

fn check_row(line: &str, index: &Index<'_>, overlaps: &mut Overlaps) -> Result<()> {
    let row: TrainingRow = serde_json::from_str(line).map_err(|_| {
        anyhow::anyhow!(
            "expected a JSON object with canonical_id, lineage_id and pre-rendered text"
        )
    })?;
    ensure!(!row.text.trim().is_empty(), "empty pre-rendered text");
    ensure!(
        !row.metadata.contains_key("messages") && !row.metadata.contains_key("instruction"),
        "expected pre-rendered text as the sole training representation"
    );
    // Match Agoge's normalized-training-payload-v1 bytes. Ignore other row metadata.
    let content_sha256 = training_text_sha256(&row.text)?;
    let keys = member_keys(
        &row.canonical_id,
        &row.lineage_id,
        row.group_id.as_deref(),
        &content_sha256,
    );
    check_keys(keys)?;
    append_overlaps(index, &row.canonical_id, keys, overlaps);
    Ok(())
}

pub(crate) fn append_overlaps<const N: usize>(
    index: &Index<'_>,
    canonical_id: &str,
    keys: [Option<Key<'_>>; N],
    overlaps: &mut Overlaps,
) {
    // Any identity path between the two sets must have at least one edge
    // crossing the boundary. Checking every shared key finds that edge.
    for key in keys.into_iter().flatten() {
        if let Some(held_out_ids) = index.get(&key) {
            overlaps.record(canonical_id, key, held_out_ids);
        }
    }
}

pub(crate) fn training_text_sha256(text: &str) -> Result<String> {
    let payload = serde_json::to_vec(&serde_json::json!({ "text": text }))?;
    Ok(hex(&Sha256::digest(payload)[..]))
}

fn member_keys<'a>(
    canonical_id: &'a str,
    lineage_id: &'a str,
    group_id: Option<&'a str>,
    content_sha256: &'a str,
) -> [Option<Key<'a>>; 4] {
    [
        Some(("canonical_id", canonical_id)),
        Some(("lineage_id", lineage_id)),
        group_id.map(|value| ("group_id", value)),
        Some(("content_sha256", content_sha256)),
    ]
}

pub(crate) fn check_keys<const N: usize>(keys: [Option<Key<'_>>; N]) -> Result<()> {
    for (field, value) in keys.into_iter().flatten() {
        ensure!(
            !value.is_empty() && value == value.trim() && !value.chars().any(char::is_control),
            "{field} must be nonempty and contain no surrounding whitespace or control characters"
        );
    }
    Ok(())
}

fn require_digest(label: &str, expected: &str) -> Result<()> {
    ensure!(
        lowercase_sha256(expected),
        "{label} requires a lowercase SHA-256 pin"
    );
    Ok(())
}

pub(crate) fn check_digest(label: &str, expected: &str, actual: &[u8]) -> Result<()> {
    ensure!(
        hex(actual) == expected,
        "{label} SHA-256 does not match its pin"
    );
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;

    #[test]
    fn snapshot_retains_the_verified_bytes_after_the_source_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("partition");
        let original = vec![7; 128 * 1024];
        fs::write(&path, &original).unwrap();
        let digest = hex(&Sha256::digest(&original));
        let mut snapshot = snapshot_pinned_artifact(
            "partition",
            PinnedFile {
                path: &path,
                sha256: &digest,
            },
            original.len() as u64,
        )
        .unwrap();
        fs::write(path, b"replacement").unwrap();
        let mut bytes = Vec::new();
        snapshot.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, original);
    }

    #[test]
    fn copy_rejects_an_over_budget_chunk_before_writing_it() {
        let mut source = tempfile::tempfile().unwrap();
        source.write_all(&[3; 32 * 1024]).unwrap();
        source.rewind().unwrap();
        let mut snapshot = tempfile::tempfile().unwrap();
        let limit = 32 * 1024 - 1;
        let err = copy_and_hash(source, &mut snapshot, limit).unwrap_err();
        assert!(err.to_string().contains("snapshot byte limit"));
        assert!(snapshot.metadata().unwrap().len() <= limit);
    }
}
