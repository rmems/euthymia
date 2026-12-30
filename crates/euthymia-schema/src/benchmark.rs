//! Offline identity check for a pinned Euthymia #19 membership manifest.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, de::IgnoredAny};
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
    members: Vec<BenchmarkMember>,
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

    let mut overlaps = Vec::new();
    check_partition("train", train, &index, &mut overlaps)?;
    check_partition("validation", validation, &index, &mut overlaps)?;
    ensure!(
        overlaps.is_empty(),
        "held-out benchmark overlap:\n{}",
        overlaps.join("\n")
    );
    Ok(())
}

pub(crate) fn load_benchmark_manifest(
    pinned: PinnedFile<'_>,
    benchmark_sha256: &str,
) -> Result<BenchmarkManifest> {
    require_digest("benchmark", benchmark_sha256)?;
    let bytes = read_pinned("benchmark membership", pinned)?;
    let manifest: BenchmarkManifest = serde_json::from_slice(&bytes)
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

fn benchmark_index(members: &[BenchmarkMember]) -> Result<Index<'_>> {
    ensure!(
        !members.is_empty(),
        "benchmark membership contains no members"
    );
    let mut index = Index::new();
    let mut canonical_ids = HashSet::new();
    for (position, member) in members.iter().enumerate() {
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
    overlaps: &mut Vec<String>,
) -> Result<()> {
    let row_count = scan_pinned_rows(
        partition,
        pinned,
        |line| line.trim().is_empty(),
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

fn open_regular(path: &Path) -> Result<File> {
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
    require_digest(label, pin.sha256)?;
    let mut file = open_regular(pin.path).with_context(|| format!("open {label}"))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .with_context(|| format!("read {label}"))?;
    check_digest(label, pin.sha256, &Sha256::digest(&bytes)[..])?;
    Ok(bytes)
}

pub(crate) fn verify_pinned_file(
    label: &str,
    pinned: PinnedFile<'_>,
    size_bytes: u64,
) -> Result<()> {
    require_digest(label, pinned.sha256)?;
    let file = open_regular(pinned.path).with_context(|| format!("open {label}"))?;
    let mut digest = Sha256::new();
    let mut reader = BufReader::new(file);
    let mut size = 0;
    loop {
        let buffer = reader.fill_buf().with_context(|| format!("read {label}"))?;
        if buffer.is_empty() {
            break;
        }
        let read = buffer.len();
        size += read as u64;
        ensure!(size <= size_bytes, "{label} size does not match its index");
        digest.update(buffer);
        reader.consume(read);
    }
    ensure!(size == size_bytes, "{label} size does not match its index");
    check_digest(label, pinned.sha256, &digest.finalize()[..])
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

fn check_row(line: &str, index: &Index<'_>, overlaps: &mut Vec<String>) -> Result<()> {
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
    overlaps: &mut Vec<String>,
) {
    // Any identity path between the two sets must have at least one edge
    // crossing the boundary. Checking every shared key finds that edge.
    for (field, value) in keys.into_iter().flatten() {
        if let Some(held_out_ids) = index.get(&(field, value)) {
            overlaps.push(format!(
                "canonical_id {canonical_id:?} shares {field} {value:?} with held-out {held_out_ids:?}"
            ));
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

fn check_digest(label: &str, expected: &str, actual: &[u8]) -> Result<()> {
    ensure!(
        hex(actual) == expected,
        "{label} SHA-256 does not match its pin"
    );
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
