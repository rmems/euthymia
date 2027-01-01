//! Offline binding between a DPO release, its parent SFT release, and an Agoge adapter.

use std::{collections::HashSet, path::Path};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use crate::{
    benchmark::{PinnedFile, check_keys, read_indexed_artifact, read_pinned_artifact},
    validate::lowercase_sha256,
};

use super::{
    HandoffInputs, Manifest, Partition, SftRights, dpo, json_object, load_manifest, pinned,
    verify_sft,
};

const CONFIG: &str = "adapter_config.json";
const WEIGHTS: &str = "adapter_model.safetensors";

pub struct DpoParentInputs<'a> {
    /// The digest must come from the reviewed DPO run binding.
    pub binding: PinnedFile<'a>,
    pub sft: HandoffInputs<'a>,
    pub dpo: HandoffInputs<'a>,
    pub sft_split_manifest: &'a Path,
    pub adapter_dir: &'a Path,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    schema_version: String,
    dpo_manifest_sha256: String,
    sft_manifest_sha256: String,
    parent_run_id: String,
    sft_split_manifest_sha256: String,
    artifact_index_sha256: String,
    base_model_name_or_path: String,
    revision: String,
    #[serde(default, deserialize_with = "super::when_present")]
    base_config_sha256: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtifactIndex {
    output_dir: String,
    artifacts: Vec<Artifact>,
    producer_provenance: ProducerProvenance,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    file: String,
    size_bytes: u64,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProducerProvenance {
    base_model_name_or_path: String,
    revision: String,
    training_split_manifest_sha256: String,
    training_split_name: String,
    training_split_sha256: String,
}

#[derive(Deserialize)]
struct AdapterConfig {
    base_model_name_or_path: String,
    revision: String,
    peft_type: String,
    task_type: String,
    #[serde(default)]
    use_dora: bool,
    r: usize,
    #[serde(default)]
    rank_pattern: std::collections::HashMap<String, usize>,
}

// Read only the version and partition commitments. Agoge owns the complete
// split schema, membership audit and any held-out payloads.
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

/// Verify the independently pinned releases and both selected adapter artifacts.
/// The caller must bind the eventual DPO configuration and loader to the claims
/// and bytes verified here.
pub fn verify_dpo_parent(inputs: DpoParentInputs<'_>) -> Result<()> {
    verify_parent(inputs, None)
}

/// Load the reviewed v2 adapter into a CPU causal LM built from its pinned base config.
pub fn verify_dpo_parent_runtime(inputs: DpoParentInputs<'_>, base_config: &Path) -> Result<()> {
    verify_parent(inputs, Some(base_config))
}

fn verify_parent(inputs: DpoParentInputs<'_>, base_config: Option<&Path>) -> Result<()> {
    let binding = load_binding(&inputs)?;
    let runtime = match (
        binding.schema_version.as_str(),
        &binding.base_config_sha256,
        base_config,
    ) {
        ("euthymia.agoge-dpo-parent.v1", None, None) => None,
        ("euthymia.agoge-dpo-parent.v2", Some(pin), Some(path)) if lowercase_sha256(pin) => {
            Some(pinned(path, pin))
        }
        _ => anyhow::bail!(
            "unsupported DPO parent binding or runtime inputs: v1 is structural only; v2 requires base_config_sha256 and --base-config"
        ),
    };
    let sft = verify_releases(inputs.sft, inputs.dpo)?;
    binding.verify_split(inputs.sft_split_manifest, &sft)?;
    binding.verify_adapter(inputs.adapter_dir, &sft.train.sha256, runtime)
}

fn load_binding(inputs: &DpoParentInputs<'_>) -> Result<Binding> {
    let bytes = read_pinned_artifact("DPO parent binding", inputs.binding)?;
    let binding: Binding = json_object(&bytes).context("invalid DPO parent binding")?;
    ensure!(
        binding.sft_manifest_sha256 == inputs.sft.manifest.sha256
            && binding.dpo_manifest_sha256 == inputs.dpo.manifest.sha256,
        "DPO parent binding requires the exact pinned SFT and DPO manifests"
    );
    check_keys([
        Some(("parent_run_id", binding.parent_run_id.as_str())),
        Some((
            "base_model_name_or_path",
            binding.base_model_name_or_path.as_str(),
        )),
    ])?;
    ensure!(
        (40..=64).contains(&binding.revision.len())
            && binding
                .revision
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
        "DPO parent binding requires a content-addressed base model revision"
    );

    Ok(binding)
}

fn verify_releases(
    parent: HandoffInputs<'_>,
    pairs: HandoffInputs<'_>,
) -> Result<Manifest<SftRights>> {
    let sft_manifest = load_manifest(parent.manifest)?;
    let dpo_manifest = dpo::load_manifest(pairs.manifest)?;
    ensure!(
        sft_manifest.benchmark_sha256 == dpo_manifest.benchmark_sha256
            && sft_manifest.benchmark_membership_sha256 == dpo_manifest.benchmark_membership_sha256,
        "parent SFT and DPO must reference the same pinned benchmark and membership"
    );
    let sft = verify_sft(parent, &sft_manifest).context("verify parent SFT release")?;
    dpo::verify_dpo(pairs, &dpo_manifest, Some(&sft)).context("verify DPO release")?;
    Ok(sft_manifest)
}

impl Binding {
    fn verify_split(&self, path: &Path, sft: &Manifest<SftRights>) -> Result<()> {
        let bytes = read_pinned_artifact(
            "Agoge frozen split manifest",
            pinned(path, &self.sft_split_manifest_sha256),
        )?;
        let split: FrozenSplit =
            json_object(&bytes).context("invalid Agoge frozen split manifest")?;
        ensure!(
            split.schema_version == "agoge.split-manifest.v1"
                && split.source.dataset_version == sft.release_version
                && split.splits.train.matches(&sft.train)
                && split.splits.validation.matches(&sft.validation),
            "Agoge frozen split manifest does not match the parent SFT release version and partitions"
        );
        Ok(())
    }

    fn verified_index(&self, adapter_dir: &Path, train_sha256: &str) -> Result<ArtifactIndex> {
        let bytes = read_pinned_artifact(
            "Agoge adapter artifact index",
            pinned(
                &adapter_dir.join("artifact_index.json"),
                &self.artifact_index_sha256,
            ),
        )?;
        let index: ArtifactIndex =
            json_object(&bytes).context("invalid Agoge adapter artifact index")?;
        self.verify_provenance(&index.producer_provenance, train_sha256)?;
        index.check_layout()?;
        Ok(index)
    }

    fn verify_adapter(
        &self,
        adapter_dir: &Path,
        train_sha256: &str,
        runtime: Option<PinnedFile<'_>>,
    ) -> Result<()> {
        let index = self.verified_index(adapter_dir, train_sha256)?;
        let config = index.required(CONFIG)?;
        let weights = index.required(WEIGHTS)?;
        let Some(base) = runtime else {
            return self.verify_files(adapter_dir, config, weights);
        };
        let snapshot = super::runtime::snapshot(
            base,
            adapter_dir,
            [(CONFIG, config.size_bytes), (WEIGHTS, weights.size_bytes)],
        )?;
        self.verify_files(snapshot.path(), config, weights)?;
        super::runtime::load(snapshot.path())
    }

    fn verify_files(&self, dir: &Path, config: &Artifact, weights: &Artifact) -> Result<()> {
        let rank = self.verify_config(dir, config)?;
        super::tensors::verify_weights(
            pinned(&dir.join(WEIGHTS), &weights.sha256),
            weights.size_bytes,
            rank,
        )
    }

    fn verify_provenance(&self, producer: &ProducerProvenance, train_sha256: &str) -> Result<()> {
        ensure!(
            producer.training_split_name == "train"
                && producer.training_split_sha256 == train_sha256
                && producer.training_split_manifest_sha256 == self.sft_split_manifest_sha256,
            "adapter provenance does not bind the parent SFT train artifact and a frozen split manifest"
        );
        ensure!(
            producer.base_model_name_or_path == self.base_model_name_or_path
                && producer.revision == self.revision,
            "adapter provenance base model or revision differs from the DPO binding"
        );
        Ok(())
    }

    fn verify_config(&self, adapter_dir: &Path, config: &Artifact) -> Result<usize> {
        let config_path = adapter_dir.join(CONFIG);
        let bytes = read_indexed_artifact(
            "adapter config",
            pinned(&config_path, &config.sha256),
            config.size_bytes,
        )?;
        let config: AdapterConfig = json_object(&bytes).context("invalid adapter config")?;
        ensure!(
            config.base_model_name_or_path == self.base_model_name_or_path
                && config.revision == self.revision
                && config.peft_type == "LORA"
                && config.task_type == "CAUSAL_LM",
            "adapter config is incompatible with the pinned base or causal LM LoRA"
        );

        ensure!(
            config.r > 0 && config.rank_pattern.is_empty(),
            "adapter requires a positive uniform LoRA rank"
        );
        ensure!(
            !config.use_dora,
            "DoRA requires magnitude tensors and is unsupported"
        );
        Ok(config.r)
    }
}

impl ArtifactIndex {
    fn check_layout(&self) -> Result<()> {
        ensure!(
            !self.output_dir.trim().is_empty(),
            "missing adapter output directory"
        );
        let mut paths = HashSet::new();
        for artifact in &self.artifacts {
            let path = artifact.file.replace('\\', "/");
            ensure!(
                !path.contains(':')
                    && path
                        .split('/')
                        .all(|part| !matches!(part, "" | "." | "..") && !part.ends_with([' ', '.']))
                    && lowercase_sha256(&artifact.sha256),
                "invalid adapter index path or digest"
            );
            let normalized = path.to_ascii_lowercase();
            ensure!(
                compatible_path(&normalized),
                "unsafe or ambiguous adapter artifact layout"
            );
            ensure!(paths.insert(normalized), "duplicate path in adapter index");
        }
        Ok(())
    }

    fn required(&self, name: &str) -> Result<&Artifact> {
        let artifact = self
            .artifacts
            .iter()
            .find(|artifact| artifact.file == name)
            .with_context(|| format!("adapter index is missing {name}"))?;
        ensure!(artifact.size_bytes > 0, "{name} is empty in adapter index");
        Ok(artifact)
    }
}

// Never resolve paths from index entries or from the producer's output_dir.
fn compatible_path(path: &str) -> bool {
    if matches!(
        path,
        "config.json" | "model.safetensors.index.json" | "artifact_index.json"
    ) {
        return false;
    }
    let name = path.rsplit('/').next().unwrap_or_default();
    if unsafe_weights(name) {
        return false;
    }
    !name.ends_with(".safetensors") || path == WEIGHTS || checkpoint_weights(path)
}

fn unsafe_weights(name: &str) -> bool {
    let model = ["adapter", "pytorch_model", "model"]
        .iter()
        .any(|prefix| name.starts_with(prefix));
    let serialized = name
        .split('.')
        .skip(1)
        .any(|suffix| matches!(suffix, "bin" | "pt" | "pth" | "pkl" | "pickle"));
    name.ends_with(".ckpt") || (model && serialized)
}

// Agoge permits checkpoint copies alongside the single selected root adapter.
fn checkpoint_weights(path: &str) -> bool {
    path.split_once('/').is_some_and(|(dir, file)| {
        file == WEIGHTS
            && dir
                .strip_prefix("checkpoint-")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}
