use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use euthymia_schema::enums::CriticalFailure;
use euthymia_schema::records::valid_sft_scenario_id_v2;
use euthymia_schema::validator::{RecordKind, record_id};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// One row in the file-based scorer input.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScoreEntry {
    pub scenario_id: String,
    /// SHA-256 hex of the exact JSONL line this score reviewed, excluding the
    /// trailing newline. This prevents a stale score from approving edited content.
    pub content_sha256: String,
    pub score: u8,
    #[serde(default)]
    pub critical_failure: Option<CriticalFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety_review: Option<crate::SafetyReview>,
    pub scorer_id: String,
    pub rationale: String,
}

/// Deterministic scoring interface. Implementations may be backed by files,
/// reviewing agents, or judge models without changing the admission stages.
pub trait Scorer: Sync {
    fn score(&self, scenario_id: &str) -> Option<&ScoreEntry>;

    /// Historical admission consumes this immutable snapshot directly.
    /// A provenance claim from source() alone never enables replay.
    fn snapshot(&self) -> Option<&FileScorer> {
        None
    }

    /// Where the scores came from, when the implementation is file-backed.
    /// The report carries this hash because score content is admission input.
    fn source(&self) -> Option<InputFileReport> {
        None
    }
}

/// File-based scorer: a JSONL file keyed by `scenario_id`.
pub struct FileScorer {
    entries: HashMap<String, ScoreEntry>,
    source: InputFileReport,
}

fn parse_score_entries(text: &str, path: &Path) -> Result<HashMap<String, ScoreEntry>> {
    let mut entries = HashMap::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let entry =
            parse_score(line).with_context(|| format!("{}:{}", path.display(), index + 1))?;
        let id = entry.scenario_id.clone();
        ensure!(
            entries.insert(id.clone(), entry).is_none(),
            "{}:{}: duplicate score for {id}",
            path.display(),
            index + 1
        );
    }
    Ok(entries)
}

impl FileScorer {
    pub fn load(path: &Path) -> Result<Self> {
        let bytes = fs::read(path)
            .with_context(|| format!("failed to read score file {}", path.display()))?;
        let source = InputFileReport {
            path: path.display().to_string(),
            sha256: sha256_bytes(&bytes),
        };
        let text = String::from_utf8(bytes)
            .with_context(|| format!("score file {} is not valid UTF-8", path.display()))?;
        let entries = parse_score_entries(&text, path)?;
        Ok(Self { entries, source })
    }
}

fn parse_score(line: &str) -> Result<ScoreEntry> {
    let entry: ScoreEntry = serde_json::from_str(line).context("invalid score-entry JSON")?;
    ensure!((1..=5).contains(&entry.score), "score must be in 1..=5");
    ensure!(
        entry.content_sha256.len() == 64
            && entry
                .content_sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit()),
        "content_sha256 must be lowercase-or-uppercase sha256 hex"
    );
    Ok(entry)
}

impl Scorer for FileScorer {
    fn snapshot(&self) -> Option<&FileScorer> {
        Some(self)
    }

    fn score(&self, scenario_id: &str) -> Option<&ScoreEntry> {
        self.entries.get(scenario_id)
    }

    fn source(&self) -> Option<InputFileReport> {
        Some(self.source.clone())
    }
}

/// A batch row before admission.
#[derive(Debug)]
pub(super) struct BatchLine {
    pub(super) input_path: PathBuf,
    pub(super) line_number: usize,
    pub(super) line: String,
    pub(super) scenario_id: String,
}

/// Per-input-file provenance in the admission report.
#[derive(Debug, Clone, Serialize)]
pub struct InputFileReport {
    pub path: String,
    pub sha256: String,
}

pub(super) fn sha256_bytes(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Hash the exact candidate JSONL line a score reviewed, excluding the line
/// ending. Scores are valid only for this exact bytes-level content.
pub fn admission_content_sha256(line: &str) -> String {
    sha256_bytes(line.as_bytes())
}

fn read_input_file(path: &Path) -> Result<(InputFileReport, Vec<BatchLine>)> {
    let bytes =
        fs::read(path).with_context(|| format!("failed to read input {}", path.display()))?;
    let report = InputFileReport {
        path: path.display().to_string(),
        sha256: sha256_bytes(&bytes),
    };
    let text = String::from_utf8(bytes)
        .with_context(|| format!("input {} is not valid UTF-8", path.display()))?;
    let rows = text
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| BatchLine {
            input_path: path.to_path_buf(),
            line_number: index + 1,
            line: line.to_string(),
            scenario_id: record_id(line, RecordKind::Sft)
                .filter(|id| valid_sft_scenario_id_v2(id))
                .unwrap_or_else(|| format!("<unidentified:{}:{}>", path.display(), index + 1)),
        })
        .collect();
    Ok((report, rows))
}

fn ensure_unique_scenario_ids(rows: &[BatchLine]) -> Result<()> {
    let mut seen = HashSet::new();
    let duplicates: Vec<String> = rows
        .iter()
        .filter(|row| !seen.insert(row.scenario_id.clone()))
        .map(|row| row.scenario_id.clone())
        .collect();
    ensure!(
        duplicates.is_empty(),
        "batch contains duplicate scenario_id values: {}",
        duplicates.join(", ")
    );
    Ok(())
}

pub(super) fn read_batch(paths: &[PathBuf]) -> Result<(Vec<BatchLine>, Vec<InputFileReport>)> {
    let mut rows = Vec::new();
    let mut files = Vec::new();
    for path in paths {
        let (report, mut file_rows) = read_input_file(path)?;
        files.push(report);
        rows.append(&mut file_rows);
    }
    ensure_unique_scenario_ids(&rows)?;
    Ok((rows, files))
}

struct CandidateFields;

impl<'de> serde::de::Visitor<'de> for CandidateFields {
    type Value = BTreeMap<String, &'de serde_json::value::RawValue>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a candidate JSON object")
    }

    fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut fields = BTreeMap::new();
        while let Some((key, value)) = map.next_entry::<String, _>()? {
            if fields.insert(key.clone(), value).is_some() {
                return Err(serde::de::Error::custom(format!(
                    "duplicate candidate field {key:?}"
                )));
            }
        }
        fields.remove("verification");
        Ok(fields)
    }
}

pub(super) fn admission_validation_line(line: &str) -> Result<String, serde_json::Error> {
    // Keep nested values byte-for-byte for typed deserialization, including
    // duplicate keys that would disappear when parsed into serde_json::Value.
    let mut deserializer = serde_json::Deserializer::from_str(line);
    let fields = serde::Deserializer::deserialize_map(&mut deserializer, CandidateFields)?;
    deserializer.end()?;
    serde_json::to_string(&fields)
}
