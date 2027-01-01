//! Bind Agoge's frozen partitions to an independently reviewed SFT release.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::benchmark::{
    PinnedFile, check_partition, load_benchmark_manifest, read_pinned_artifact,
};

use super::{Manifest, Partition, SftRights, json_object, pinned};

#[derive(Deserialize)]
struct FrozenSplit {
    schema_version: String,
    source: SplitSource,
    splits: SplitArtifacts,
}

#[derive(Deserialize)]
struct SplitSource {
    dataset_version: String,
}

#[derive(Deserialize)]
struct SplitArtifacts {
    train: SplitArtifact,
    validation: SplitArtifact,
}

#[derive(Deserialize)]
struct SplitArtifact {
    sha256: String,
    record_count: usize,
}

impl SplitArtifact {
    fn matches(&self, partition: &Partition) -> bool {
        self.sha256 == partition.sha256 && self.record_count == partition.rows
    }
}

// Parent adapter verification needs only the release commitments. Only a native
// SFT run requires artifact paths and an Agoge-internal holdout.
pub(super) fn verified_manifest(pin: PinnedFile<'_>, sft: &Manifest<SftRights>) -> Result<Vec<u8>> {
    let bytes = read_pinned_artifact("Agoge frozen split manifest", pin)?;
    let split: FrozenSplit = json_object(&bytes).context("invalid Agoge frozen split manifest")?;
    ensure!(
        split.schema_version == "agoge.split-manifest.v1"
            && split.source.dataset_version == sft.release_version
            && split.splits.train.matches(&sft.train)
            && split.splits.validation.matches(&sft.validation),
        "Agoge frozen split manifest does not match the parent SFT release version and partitions"
    );
    Ok(bytes)
}

#[derive(Deserialize)]
struct NativeLayout {
    splits: NativeSplits,
}

#[derive(Deserialize)]
struct NativeSplits {
    train: ArtifactPath,
    validation: ArtifactPath,
    held_out: NativeHoldout,
}

#[derive(Deserialize)]
struct ArtifactPath {
    path: String,
}

#[derive(Deserialize)]
struct NativeHoldout {
    path: String,
    sha256: String,
    record_count: usize,
}

impl NativeSplits {
    fn validated_holdout(self, sft: &Manifest<SftRights>) -> Result<NativeHoldout> {
        ensure!(
            self.train.path == "splits/train.jsonl"
                && self.validation.path == "splits/validation.jsonl"
                && self.held_out.path == "splits/held_out.jsonl",
            "training requires the canonical Agoge frozen split layout"
        );
        ensure!(
            self.held_out.sha256 != sft.benchmark_sha256
                && self.held_out.sha256 != sft.benchmark_membership_sha256,
            "Agoge internal held_out must be separate from the Euthymia benchmark"
        );
        Ok(self.held_out)
    }
}

pub(super) fn internal_holdout_pin(
    pin: PinnedFile<'_>,
    sft: &Manifest<SftRights>,
    membership: &Path,
) -> Result<String> {
    let bytes = verified_manifest(pin, sft)?;
    let layout: NativeLayout = json_object(&bytes).context("missing native Agoge split layout")?;
    let held_out = layout.splits.validated_holdout(sft)?;
    let benchmark = load_benchmark_manifest(
        pinned(membership, &sft.benchmark_membership_sha256),
        &sft.benchmark_sha256,
    )?;
    let internal = pin.path.with_file_name("splits").join("held_out.jsonl");
    let mut overlaps = Vec::new();
    let count = check_partition(
        "Agoge internal held_out",
        pinned(&internal, &held_out.sha256),
        &benchmark.index()?,
        &mut overlaps,
        super::agoge_blank_line,
    )?;
    ensure!(
        overlaps.is_empty(),
        "Agoge internal held_out overlaps the benchmark:\n{}",
        overlaps.join("\n")
    );
    ensure!(
        count == held_out.record_count,
        "Agoge internal held_out row count does not match"
    );
    Ok(held_out.sha256)
}
