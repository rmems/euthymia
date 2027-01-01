//! Read-only preflight for independently reviewed SFT and DPO handoffs to Agoge.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, Visitor},
};

use crate::{
    GenerationSurface, SftRecordV2, VerificationResult, VerificationStatus,
    benchmark::{
        PinnedFile, TrainingRow, read_pinned, scan_pinned_rows, training_text_sha256,
        verify_disjoint,
    },
    records::{CONTRACT_VERSION, SFT_V2_SCHEMA_VERSION},
    validator::{RecordKind, RecordValidator},
};

mod dpo;
mod parent;
mod parquet;
mod runtime;
mod tensors;

pub use dpo::verify_dpo_handoff;
pub use parent::{DpoParentInputs, verify_dpo_parent, verify_dpo_parent_runtime};

const VERSION: &str = "euthymia.agoge-admission.v1";

/// Local inputs. The manifest pin must come from reviewed release metadata.
/// Every other pin is read from that exact manifest.
pub struct HandoffInputs<'a> {
    pub manifest: PinnedFile<'a>,
    pub admitted: &'a Path,
    pub admission_report: &'a Path,
    pub rights_evidence: &'a Path,
    pub benchmark_membership: &'a Path,
    pub train: &'a Path,
    pub validation: &'a Path,
}

pub use HandoffInputs as SftHandoff;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest<R> {
    schema_version: String,
    objective: String,
    dataset_id: String,
    release_version: String,
    contract_version: String,
    record_schema_version: u32,
    admitted_sha256: String,
    admission_report_sha256: String,
    benchmark_sha256: String,
    benchmark_membership_sha256: String,
    rights: R,
    train: Partition,
    validation: Partition,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SftRights {
    source_kind: String,
    source_license: String,
    sft_training_permitted: bool,
    private_conversations: bool,
    evidence_sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Partition {
    sha256: String,
    rows: usize,
    #[serde(default, deserialize_with = "when_present")]
    parquet: Option<parquet::Artifact>,
}

// A missing release field may be optional. An explicit null still has to fail.
fn when_present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

// These are the fields needed from the report written by euthymia-admit.
// Other fields (including scorer rationale) are never reported by preflight.
#[derive(Deserialize)]
struct AdmissionReport {
    pipeline_version: String,
    contract_version: String,
    schema_versions: Vec<u32>,
    admitted_sha256: Option<String>,
    #[serde(deserialize_with = "unique_verdicts")]
    rows: HashMap<String, Verdict>,
}

fn unique_verdicts<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<HashMap<String, Verdict>, D::Error> {
    struct Verdicts;

    impl<'de> Visitor<'de> for Verdicts {
        type Value = HashMap<String, Verdict>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a map of unique scenario verdicts")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut rows = HashMap::new();
            while let Some((id, verdict)) = map.next_entry()? {
                if rows.insert(id, verdict).is_some() {
                    return Err(de::Error::custom("duplicate scenario verdict"));
                }
            }
            Ok(rows)
        }
    }

    deserializer.deserialize_map(Verdicts)
}

#[derive(Deserialize)]
struct Verdict {
    verdict: VerificationStatus,
    rule: Option<serde::de::IgnoredAny>,
    rubric_score: Option<u8>,
    critical_failure: Option<serde::de::IgnoredAny>,
    privacy_pass: Option<bool>,
    scorer_id: Option<String>,
    output_written: bool,
}

impl Verdict {
    fn admitted(&self) -> bool {
        self.verdict == VerificationStatus::Admitted
            && self.output_written
            && self.rule.is_none()
            && self.critical_failure.is_none()
    }

    fn verify_score(
        &self,
        verification: &VerificationResult,
        pipeline_version: &str,
    ) -> Result<()> {
        let scorer = self
            .scorer_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .context("admission report has no independent scorer")?;
        let verified_by = format!("{pipeline_version} + scorer {scorer}");
        ensure!(
            matches!(verification.rubric_score, Some(4..=5))
                && verification.rubric_score == self.rubric_score
                && verification.verified_by.as_deref() == Some(verified_by.as_str()),
            "SFT record has no matching independent passing score"
        );
        Ok(())
    }
}

struct AdmittedRow {
    lineage_id: String,
    text_sha256: String,
    prompt_sha256: String,
    partition: Option<&'static str>,
}

impl AdmittedRow {
    fn verify_projection(&self, row: &TrainingRow) -> Result<String> {
        let text_sha256 = training_text_sha256(&row.text)?;
        ensure!(
            row.lineage_id == self.lineage_id && text_sha256 == self.text_sha256,
            "projection does not match admitted source lineage or text"
        );
        Ok(text_sha256)
    }
}

/// Check admission, the exact Agoge text projection, and held-out membership.
/// A successful check is scoped to these exact pins. Consumers must bind their
/// data loader to the same bytes.
pub fn verify_sft_handoff(inputs: SftHandoff<'_>) -> Result<()> {
    let manifest = load_manifest(inputs.manifest)?;
    verify_sft(inputs, &manifest).map(|_| ())
}

fn verify_sft(inputs: SftHandoff<'_>, manifest: &Manifest<SftRights>) -> Result<SplitMembership> {
    verify_rights_evidence(pinned(
        inputs.rights_evidence,
        &manifest.rights.evidence_sha256,
    ))?;
    let report = load_admission_report(
        pinned(inputs.admission_report, &manifest.admission_report_sha256),
        &manifest.admitted_sha256,
    )?;
    let admitted = load_admitted(pinned(inputs.admitted, &manifest.admitted_sha256), &report)?;

    let mut membership = SplitMembership {
        admitted,
        prompts: HashMap::new(),
        partitions: HashMap::new(),
    };
    membership.check("train", inputs.train, &manifest.train)?;
    membership.check("validation", inputs.validation, &manifest.validation)?;
    ensure!(
        membership
            .admitted
            .values()
            .all(|row| row.partition.is_some()),
        "an admitted scenario is missing from the SFT partitions"
    );
    verify_disjoint(
        pinned(
            inputs.benchmark_membership,
            &manifest.benchmark_membership_sha256,
        ),
        &manifest.benchmark_sha256,
        pinned(inputs.train, &manifest.train.sha256),
        pinned(inputs.validation, &manifest.validation.sha256),
    )?;
    manifest.verify_parquet(&inputs)?;
    Ok(membership)
}

fn verify_rights_evidence(pin: PinnedFile<'_>) -> Result<()> {
    let evidence = read_pinned("rights evidence", pin)?;
    ensure!(!evidence.is_empty(), "rights evidence is empty");
    Ok(())
}

fn pinned<'a>(path: &'a Path, sha256: &'a str) -> PinnedFile<'a> {
    PinnedFile { path, sha256 }
}

fn load_manifest(pin: PinnedFile<'_>) -> Result<Manifest<SftRights>> {
    let bytes = read_pinned("SFT handoff manifest", pin)?;
    let manifest: Manifest<SftRights> =
        json_object(&bytes).context("invalid SFT handoff manifest")?;
    manifest.check_format()?;
    ensure!(
        manifest.objective == "sft",
        "preflight requires the SFT objective"
    );
    ensure!(
        !manifest.dataset_id.trim().is_empty() && !manifest.release_version.trim().is_empty(),
        "handoff requires a dataset ID and release version"
    );
    ensure!(
        manifest.record_schema_version == SFT_V2_SCHEMA_VERSION
            && manifest.contract_version == CONTRACT_VERSION,
        "unsupported SFT record schema or behavioral contract version"
    );
    ensure!(
        !manifest.rights.private_conversations && manifest.rights.source_kind == "fictional",
        "handoff requires fictional sources and excludes private conversations"
    );
    ensure!(
        manifest.rights.sft_training_permitted && !manifest.rights.source_license.trim().is_empty(),
        "handoff requires explicit SFT training permission and a source license"
    );
    ensure!(
        manifest.train.rows > 0 && manifest.validation.rows > 0,
        "handoff requires nonempty train and validation partitions"
    );
    Ok(manifest)
}

fn load_admission_report(pin: PinnedFile<'_>, admitted_sha256: &str) -> Result<AdmissionReport> {
    let bytes = read_pinned("admission report", pin)?;
    let report: AdmissionReport = json_object(&bytes).context("invalid admission report")?;
    ensure!(
        report.admitted_sha256.as_deref() == Some(admitted_sha256),
        "admission report does not bind the admitted SFT JSONL"
    );
    ensure!(
        report.contract_version == CONTRACT_VERSION
            && report.schema_versions.contains(&SFT_V2_SCHEMA_VERSION),
        "admission report does not cover the SFT record schema and contract"
    );
    ensure!(
        report
            .pipeline_version
            .strip_prefix("euthymia-admit ")
            .is_some_and(|version| !version.trim().is_empty()),
        "admission report requires an euthymia-admit version"
    );
    Ok(report)
}

fn json_object<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T> {
    ensure!(
        bytes
            .iter()
            .find(|&&byte| !matches!(byte, b' ' | b'\r' | b'\t' | b'\n'))
            == Some(&b'{'),
        "expected a JSON object"
    );
    // The pinned-file scanner supplies the row position. Parser errors can quote row contents.
    serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!("invalid JSON object"))
}

fn agoge_blank_line(line: &str) -> bool {
    // Agoge uses bytes.strip() before parsing JSON, so Unicode spaces are data.
    line.trim_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c'])
        .is_empty()
}

fn load_admitted(
    pin: PinnedFile<'_>,
    report: &AdmissionReport,
) -> Result<HashMap<String, AdmittedRow>> {
    let validator = RecordValidator::new(RecordKind::Sft)?;
    let mut admitted = HashMap::new();
    scan_pinned_rows("admitted SFT", pin, agoge_blank_line, |line| {
        let row: SftRecordV2 = json_object(line.as_bytes()).context("expected an SFT v2 record")?;
        ensure!(
            validator.validate_line(line).is_empty(),
            "invalid SFT v2 record"
        );
        // The v1 handoff has no evidence for model-specific rights or independent teacher review.
        ensure!(
            row.provenance.generation_surface == GenerationSurface::Procedural,
            "teacher-origin SFT requires model-specific rights and independent review evidence"
        );
        verify_admission(&row, report)?;
        let text = format!("User: {}\nAssistant: {}", row.user_message, row.response);
        let identity = AdmittedRow {
            lineage_id: row.lineage_id,
            text_sha256: training_text_sha256(&text)?,
            prompt_sha256: training_text_sha256(&row.user_message)?,
            partition: None,
        };
        ensure!(
            admitted.insert(row.scenario_id, identity).is_none(),
            "duplicate admitted SFT scenario"
        );
        Ok(())
    })?;
    Ok(admitted)
}

fn verify_admission(row: &SftRecordV2, report: &AdmissionReport) -> Result<()> {
    let verification = row
        .verification
        .as_ref()
        .context("SFT record is unverified")?;
    let verdict = report
        .rows
        .get(&row.scenario_id)
        .context("SFT record is missing from admission report")?;
    ensure!(
        !row.is_negative_fixture
            && verification.status == VerificationStatus::Admitted
            && verification.critical_failure.is_none()
            && verdict.admitted(),
        "SFT record has no successful admission verdict"
    );
    ensure!(
        verification.privacy_pass == Some(true) && verdict.privacy_pass == Some(true),
        "SFT record has no passing privacy review"
    );
    verdict.verify_score(verification, &report.pipeline_version)
}

struct SplitMembership {
    admitted: HashMap<String, AdmittedRow>,
    // Distinct SFT examples can share a prompt. Keep both assignments so
    // a DPO pair cannot reuse a prompt from the opposite partition.
    prompts: HashMap<&'static str, HashSet<String>>,
    partitions: HashMap<&'static str, HashMap<String, &'static str>>,
}

impl SplitMembership {
    fn check(&mut self, label: &'static str, path: &Path, expected: &Partition) -> Result<()> {
        let count = scan_pinned_rows(
            label,
            pinned(path, &expected.sha256),
            agoge_blank_line,
            |line| self.check_row(label, line),
        )?;
        ensure!(
            count == expected.rows,
            "{label} row count does not match manifest"
        );
        Ok(())
    }

    fn check_row(&mut self, label: &'static str, line: &str) -> Result<()> {
        let row: TrainingRow =
            json_object(line.as_bytes()).context("invalid SFT text projection")?;
        ensure!(
            row.metadata.is_empty(),
            "unexpected field in SFT text projection"
        );
        let source = self
            .admitted
            .get_mut(&row.canonical_id)
            .context("projection has no admitted source")?;
        let text_sha256 = source.verify_projection(&row)?;
        ensure!(
            source.partition.replace(label).is_none(),
            "duplicate canonical_id in SFT partitions"
        );
        self.prompts
            .entry(label)
            .or_default()
            .insert(std::mem::take(&mut source.prompt_sha256));
        self.keep_in_partition(label, "lineage_id", row.lineage_id)?;
        self.keep_in_partition(label, "content_sha256", text_sha256)?;
        if let Some(group_id) = row.group_id {
            self.keep_in_partition(label, "group_id", group_id)?;
        }
        Ok(())
    }

    fn keep_in_partition(
        &mut self,
        partition: &'static str,
        field: &'static str,
        value: String,
    ) -> Result<()> {
        let existing = self
            .partitions
            .entry(field)
            .or_default()
            .entry(value)
            .or_insert(partition);
        ensure!(
            *existing == partition,
            "{field} crosses train and validation"
        );
        Ok(())
    }

    fn conflicting_partition(&self, label: &str, field: &str, value: &str) -> Option<&'static str> {
        match field {
            "prompt_sha256" => self.prompts.iter().find_map(|(&partition, prompts)| {
                (partition != label && prompts.contains(value)).then_some(partition)
            }),
            "canonical_id" => self.admitted.get(value)?.partition.filter(|&p| p != label),
            _ => self
                .partitions
                .get(field)?
                .get(value)
                .copied()
                .filter(|&p| p != label),
        }
    }
}
