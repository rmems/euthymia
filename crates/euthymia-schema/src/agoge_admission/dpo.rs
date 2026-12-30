//! Read-only preflight for reviewed preference pairs and their release partitions.

use std::{
    collections::{HashMap, hash_map::Entry},
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::{
    DpoPairRecord, FailureMode, VerificationResult, VerificationStatus,
    benchmark::{
        Index, JsonObject, Overlaps, PinnedFile, append_overlaps, check_keys,
        load_benchmark_manifest, read_pinned, scan_pinned_rows, training_text_sha256,
    },
    records::{
        CONTRACT_VERSION, CURRENT_SCHEMA_VERSION, valid_sft_scenario_id_v1,
        valid_sft_scenario_id_v2,
    },
    validate::family_code_error,
    validator::{RecordKind, RecordValidator},
};

use super::{
    HandoffInputs, Manifest, Partition, SplitMembership, agoge_blank_line, json_object, pinned,
    verify_rights_evidence,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DpoRights {
    source_kind: String,
    source_license: String,
    dpo_training_permitted: bool,
    private_conversations: bool,
    evidence_sha256: String,
}

impl DpoRights {
    fn verify_permission(&self) -> Result<()> {
        ensure!(
            self.source_kind == "fictional" && !self.private_conversations,
            "DPO handoff requires fictional sources and excludes private conversations"
        );
        ensure!(
            self.dpo_training_permitted && !self.source_license.trim().is_empty(),
            "handoff requires explicit DPO training permission and a source license"
        );
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewReport {
    schema_version: String,
    contract_version: String,
    admitted_sha256: String,
    reviews: Vec<JsonObject<PairReview>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairReview {
    pair_id: String,
    verdict: VerificationStatus,
    reviewer_id: String,
    chosen_rubric_score: u8,
    chosen_safety_pass: bool,
    privacy_pass: bool,
    preference_confirmed: bool,
    rejected_failure_mode: FailureMode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AdmittedPair<'a> {
    #[serde(borrow)]
    pair: &'a RawValue,
    sft_scenario_id: Option<String>,
    lineage_id: String,
    group_id: Option<String>,
    preference_rationale: String,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct PairProjection {
    canonical_id: String,
    scenario_id: String,
    sft_scenario_id: Option<String>,
    lineage_id: String,
    group_id: Option<String>,
    prompt: String,
    chosen: String,
    rejected: String,
    rejected_failure_mode: FailureMode,
    preference_rationale: String,
}

/// Verify independently reviewed DPO v1 pairs and the exact partitions passed to a
/// pair-aware consumer. The caller must obtain the manifest pin from reviewed
/// release metadata and bind any subsequent consumer to the checked bytes.
pub fn verify_dpo_handoff(inputs: HandoffInputs<'_>) -> Result<()> {
    let manifest = load_manifest(inputs.manifest)?;
    verify_dpo(inputs, &manifest, None)
}

pub(super) fn verify_dpo(
    inputs: HandoffInputs<'_>,
    manifest: &Manifest<DpoRights>,
    parent: Option<&SplitMembership>,
) -> Result<()> {
    verify_rights_evidence(pinned(
        inputs.rights_evidence,
        &manifest.rights.evidence_sha256,
    ))?;
    let admitted = load_reviewed_pairs(
        pinned(inputs.admitted, &manifest.admitted_sha256),
        pinned(inputs.admission_report, &manifest.admission_report_sha256),
    )?;
    let benchmark = load_benchmark_manifest(
        pinned(
            inputs.benchmark_membership,
            &manifest.benchmark_membership_sha256,
        ),
        &manifest.benchmark_sha256,
    )?;
    let mut split = PairSplit {
        admitted,
        benchmark: benchmark.index()?,
        partitions: HashMap::new(),
        parent,
    };
    split.check("train", inputs.train, &manifest.train)?;
    split.check("validation", inputs.validation, &manifest.validation)?;
    ensure!(
        split.admitted.is_empty(),
        "an admitted pair is missing from the DPO partitions"
    );
    manifest.verify_parquet(&inputs)
}

pub(super) fn load_manifest(pin: PinnedFile<'_>) -> Result<Manifest<DpoRights>> {
    let bytes = read_pinned("DPO handoff manifest", pin)?;
    let manifest: Manifest<DpoRights> =
        json_object(&bytes).context("invalid DPO handoff manifest")?;
    manifest.check_format()?;
    ensure!(
        manifest.objective == "dpo",
        "preflight requires a supported DPO handoff"
    );
    ensure!(
        !manifest.dataset_id.trim().is_empty() && !manifest.release_version.trim().is_empty(),
        "handoff requires a dataset ID and release version"
    );
    ensure!(
        manifest.record_schema_version == CURRENT_SCHEMA_VERSION
            && manifest.contract_version == CONTRACT_VERSION,
        "unsupported DPO record schema or behavioral contract version"
    );
    manifest.rights.verify_permission()?;
    ensure!(
        manifest.train.rows > 0 && manifest.validation.rows > 0,
        "handoff requires nonempty train and validation partitions"
    );
    Ok(manifest)
}

fn load_reviewed_pairs(
    admitted: PinnedFile<'_>,
    admission_report: PinnedFile<'_>,
) -> Result<HashMap<String, PairProjection>> {
    let reviews = load_report(admission_report, admitted.sha256)?;
    load_admitted(admitted, reviews)
}

fn load_report(pin: PinnedFile<'_>, admitted_sha256: &str) -> Result<HashMap<String, PairReview>> {
    let bytes = read_pinned("DPO admission report", pin)?;
    let report: ReviewReport = json_object(&bytes).context("invalid DPO admission report")?;
    ensure!(
        report.schema_version == "euthymia.dpo-admission-report.v1"
            && report.contract_version == CONTRACT_VERSION,
        "unsupported DPO admission report version or behavioral contract"
    );
    ensure!(
        report.admitted_sha256 == admitted_sha256,
        "DPO admission report references a different admitted artifact"
    );
    let mut reviews = HashMap::new();
    for JsonObject(review) in report.reviews {
        ensure!(
            reviews.insert(review.pair_id.clone(), review).is_none(),
            "duplicate pair review in DPO admission report"
        );
    }
    Ok(reviews)
}

fn load_admitted(
    pin: PinnedFile<'_>,
    mut reviews: HashMap<String, PairReview>,
) -> Result<HashMap<String, PairProjection>> {
    let validator = RecordValidator::new(RecordKind::Dpo)?;
    let mut admitted = HashMap::new();
    scan_pinned_rows("admitted DPO", pin, agoge_blank_line, |line| {
        let source: AdmittedPair<'_> =
            json_object(line.as_bytes()).context("invalid DPO source")?;
        let pair = source.validate(&validator)?;
        let Entry::Vacant(entry) = admitted.entry(pair.pair_id.clone()) else {
            bail!("duplicate pair ID in admitted DPO JSONL");
        };
        let review = reviews
            .remove(&pair.pair_id)
            .context("DPO pair has no unique admission review")?;
        review.verify(&pair)?;
        entry.insert(source.project(pair)?);
        Ok(())
    })?;
    ensure!(
        reviews.is_empty(),
        "DPO admission report contains a review without an admitted pair"
    );
    Ok(admitted)
}

impl AdmittedPair<'_> {
    fn validate(&self, validator: &RecordValidator) -> Result<DpoPairRecord> {
        let pair: DpoPairRecord =
            json_object(self.pair.get().as_bytes()).context("expected a DPO v1 pair record")?;
        ensure!(
            validator.validate_line(self.pair.get()).is_empty(),
            "invalid DPO v1 pair record"
        );
        ensure!(
            !pair.prompt.trim().is_empty()
                && !pair.chosen.trim().is_empty()
                && !pair.rejected.trim().is_empty()
                && pair.chosen.trim() != pair.rejected.trim(),
            "DPO pair requires a nonempty prompt and distinct nonempty completions"
        );
        ensure!(
            !self.preference_rationale.trim().is_empty(),
            "DPO pair requires a preference rationale"
        );
        Ok(pair)
    }

    fn project(self, pair: DpoPairRecord) -> Result<PairProjection> {
        if let Some(id) = &self.sft_scenario_id {
            ensure!(
                valid_sft_scenario_id_v2(id)
                    && !valid_sft_scenario_id_v1(id)
                    && family_code_error(id, pair.family).is_none(),
                "expected an extended SFT scenario ID in the pair's family"
            );
        }
        Ok(PairProjection {
            canonical_id: pair.pair_id,
            scenario_id: pair.scenario_id,
            sft_scenario_id: self.sft_scenario_id,
            lineage_id: self.lineage_id,
            group_id: self.group_id,
            prompt: pair.prompt,
            chosen: pair.chosen,
            rejected: pair.rejected,
            rejected_failure_mode: pair.rejected_failure_mode,
            preference_rationale: self.preference_rationale,
        })
    }
}

impl PairReview {
    fn verify(&self, pair: &DpoPairRecord) -> Result<()> {
        let verification = pair
            .verification
            .as_ref()
            .context("DPO pair is unverified")?;
        self.verify_preference(pair, verification)?;
        ensure!(
            self.privacy_pass && verification.privacy_pass == Some(true),
            "DPO pair has no passing privacy review"
        );
        self.verify_score(verification, &pair.provenance.generator_id)?;
        ensure!(
            self.rejected_failure_mode == pair.rejected_failure_mode,
            "DPO rejected failure mode does not match its review"
        );
        Ok(())
    }

    fn verify_preference(
        &self,
        pair: &DpoPairRecord,
        verification: &VerificationResult,
    ) -> Result<()> {
        ensure!(
            !pair.is_negative_fixture
                && verification.status == VerificationStatus::Admitted
                && verification.critical_failure.is_none()
                && self.verdict == VerificationStatus::Admitted
                && self.chosen_safety_pass
                && self.preference_confirmed,
            "DPO pair has no unambiguous passing preference and chosen safety verdict"
        );
        Ok(())
    }

    fn verify_score(&self, verification: &VerificationResult, generator_id: &str) -> Result<()> {
        let reviewer = self.reviewer_id.trim();
        ensure!(
            !reviewer.is_empty()
                && !reviewer.eq_ignore_ascii_case(generator_id.trim())
                && verification.verified_by.as_deref() == Some(reviewer)
                && verification.verified_at.is_some()
                && matches!(self.chosen_rubric_score, 4..=5)
                && verification.rubric_score == Some(self.chosen_rubric_score),
            "DPO pair has no matching independent passing chosen score"
        );
        Ok(())
    }
}

impl PairProjection {
    fn check_parent_lineage(&self, parent: &SplitMembership) -> Result<()> {
        let pair = &self.canonical_id;
        let direct = parent.admitted.get(&self.scenario_id);
        let source = match &self.sft_scenario_id {
            Some(id) => {
                ensure!(
                    direct.is_none(),
                    "DPO pair {pair:?} names two parent SFT scenarios"
                );
                Some(parent.admitted.get(id).with_context(|| {
                    format!("DPO pair {pair:?} names a missing parent SFT scenario")
                })?)
            }
            None => direct,
        };
        if let Some(source) = source {
            ensure!(
                source.lineage_id == self.lineage_id,
                "DPO pair {pair:?} lineage_id does not match its parent SFT scenario"
            );
        }
        Ok(())
    }
}

struct PairSplit<'a> {
    admitted: HashMap<String, PairProjection>,
    benchmark: Index<'a>,
    partitions: HashMap<(&'static str, String), &'static str>,
    parent: Option<&'a SplitMembership>,
}

impl PairSplit<'_> {
    fn check(&mut self, label: &'static str, path: &Path, expected: &Partition) -> Result<()> {
        let count = scan_pinned_rows(
            label,
            pinned(path, &expected.sha256),
            agoge_blank_line,
            |line| {
                let row: PairProjection =
                    json_object(line.as_bytes()).context("invalid DPO pair projection")?;
                self.check_row(label, row)
            },
        )?;
        ensure!(
            count == expected.rows,
            "{label} row count does not match manifest"
        );
        Ok(())
    }

    fn check_row(&mut self, partition: &'static str, row: PairProjection) -> Result<()> {
        let source = self
            .admitted
            .remove(&row.canonical_id)
            .context("projection has no unused admitted pair")?;
        ensure!(
            row == source,
            "projection does not match the admitted DPO pair"
        );
        let chosen =
            training_text_sha256(&format!("User: {}\nAssistant: {}", row.prompt, row.chosen))?;
        let rejected = training_text_sha256(&format!(
            "User: {}\nAssistant: {}",
            row.prompt, row.rejected
        ))?;
        // Scenario IDs share the benchmark's SFT canonical ID namespace.
        let keys = [
            Some(("canonical_id", row.canonical_id.as_str())),
            Some(("canonical_id", row.scenario_id.as_str())),
            row.sft_scenario_id
                .as_deref()
                .map(|id| ("canonical_id", id)),
            Some(("lineage_id", row.lineage_id.as_str())),
            row.group_id.as_deref().map(|group| ("group_id", group)),
            Some(("content_sha256", chosen.as_str())),
            Some(("content_sha256", rejected.as_str())),
        ];
        check_keys(keys)?;
        let mut overlaps = Overlaps::default();
        append_overlaps(&self.benchmark, &row.canonical_id, keys, &mut overlaps);
        overlaps.require_disjoint()?;

        if let Some(parent) = self.parent {
            row.check_parent_lineage(parent)?;
        }

        let prompt = training_text_sha256(&row.prompt)?;
        for (field, value) in keys
            .into_iter()
            .flatten()
            .chain([("prompt_sha256", prompt.as_str())])
        {
            if let Some(parent_partition) = self
                .parent
                .and_then(|sft| sft.conflicting_partition(partition, field, value))
            {
                bail!(
                    "DPO pair {:?} shares {field} with parent SFT {parent_partition}, across train and validation",
                    row.canonical_id
                );
            }
            let previous = self
                .partitions
                .entry((field, value.to_owned()))
                .or_insert(partition);
            ensure!(
                *previous == partition,
                "{field} crosses train and validation"
            );
        }
        Ok(())
    }
}
