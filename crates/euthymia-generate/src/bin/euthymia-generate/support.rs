use super::*;

pub(super) fn workspace_root() -> Result<PathBuf> {
    std::env::current_dir().context("failed to resolve current workspace directory")
}

pub(super) fn load_config(path: &Path) -> Result<GenerationConfig> {
    let bytes =
        fs::read(path).with_context(|| format!("failed to read config {}", path.display()))?;
    let config: GenerationConfig = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid generation config {}", path.display()))?;
    config.validate()?;
    Ok(config)
}

pub(super) fn config_sha256(config: &GenerationConfig) -> Result<String> {
    Ok(sha256_hex(
        canonical_json_string(&serde_json::to_value(config)?).as_bytes(),
    ))
}

fn read_root_file(root: &Path, relative: &Path, label: &str) -> Result<Vec<u8>> {
    let path = root.join(relative);
    fs::read(&path).with_context(|| format!("failed to read {label} {}", path.display()))
}

fn template_material(root: &Path, config: &GenerationConfig) -> Result<Vec<u8>> {
    let version = config.template_version()?;
    let descriptor = Path::new(&config.template_set.path).join("template-set.json");
    let descriptor_bytes = read_root_file(root, &descriptor, "template-set descriptor")?;
    let descriptor_value: serde_json::Value = serde_json::from_slice(&descriptor_bytes)
        .context("template-set descriptor is not valid JSON")?;
    ensure!(
        descriptor_value["schema"] == version.descriptor_schema(),
        "template-set descriptor schema must be {} for template_set.version {}",
        version.descriptor_schema(),
        version.as_str()
    );
    ensure!(
        descriptor_value["version"] == config.template_set.version,
        "template-set descriptor version must match template_set.version"
    );
    ensure!(
        descriptor_value["id"] == config.template_set.id,
        "template-set descriptor id must match template_set.id"
    );
    let mut material = b"descriptor\n".to_vec();
    material.extend(descriptor_bytes);
    for (relative, label, marker) in [
        (
            "crates/euthymia-generate/src/text.rs",
            "template implementation",
            "\nimplementation\n",
        ),
        (
            "crates/euthymia-generate/src/procedural.rs",
            "procedural implementation",
            "\nprocedural\n",
        ),
        (
            "crates/euthymia-generate/src/plan.rs",
            "planner implementation",
            "\nplan\n",
        ),
        (
            "crates/euthymia-generate/src/hyperagent_task.rs",
            "Hyperagent task implementation",
            "\nhyperagent-task\n",
        ),
    ] {
        material.extend_from_slice(marker.as_bytes());
        material.extend(read_root_file(root, Path::new(relative), label)?);
    }
    if version == TemplateVersion::V2 {
        material.extend_from_slice(b"\ntemplate-v2\n");
        material.extend(read_root_file(
            root,
            Path::new("crates/euthymia-generate/src/template_v2.rs"),
            "v2 template implementation",
        )?);
    }
    Ok(material)
}
pub(super) fn contract_hash(config: &GenerationConfig, root: &Path) -> Result<String> {
    let contract_bytes = read_root_file(root, Path::new(&config.contract_path), "contract")?;
    anyhow::ensure!(
        contract_bytes == include_bytes!("../../../../../contract/V0.1.0.md"),
        "generation requires the exact V0.1.0 contract"
    );
    Ok(sha256_hex(&contract_bytes))
}

pub(super) fn input_hashes(
    config: &GenerationConfig,
    root: &Path,
) -> Result<(InputHashes, Taxonomy)> {
    let taxonomy = load_taxonomy(config, root)?;
    let template_sha256 = sha256_hex(&template_material(root, config)?);
    let contract_sha256 = contract_hash(config, root)?;
    Ok((
        InputHashes {
            config_sha256: config_sha256(config)?,
            template_sha256,
            taxonomy_sha256: taxonomy.taxonomy_sha256.clone(),
            contract_sha256,
        },
        taxonomy,
    ))
}

pub(super) fn load_campaign_context(
    config_path: &Path,
    state_dir: &Path,
) -> Result<(GenerationConfig, CampaignState, CampaignPlan, Taxonomy)> {
    let config = load_config(config_path)?;
    let root = workspace_root()?;
    let (hashes, taxonomy) = input_hashes(&config, &root)?;
    let plan = build_plan(
        &taxonomy,
        config.campaign.target_candidates,
        config.campaign.batch_size,
        config.seed,
    )?;
    let mut campaign = initialize_or_load(state_dir, &config, &hashes)?;
    if campaign.generation == 0 {
        save_campaign(state_dir, &mut campaign)?;
    }
    Ok((config, campaign, plan, taxonomy))
}

pub(super) fn validate_batch_name(batch_id: &str) -> Result<()> {
    ensure!(
        (1..=80).contains(&batch_id.len())
            && batch_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')),
        "batch id may contain only ASCII letters, digits, '-' and '_' and must be 1-80 chars"
    );
    Ok(())
}

pub(super) fn bounded_rejected_row_count(path: &Path, byte_limit: usize) -> (usize, bool) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return (1, false);
    };
    if !metadata.is_file() {
        return (1, false);
    }
    let Ok(file) = fs::File::open(path) else {
        return (1, false);
    };
    let mut bytes = Vec::new();
    if file
        .take(byte_limit as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return (1, false);
    }
    if bytes.len() > byte_limit {
        return (1, false);
    }
    let rows = bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .count()
        .max(1);
    (rows, true)
}

pub(super) fn select_batch(
    campaign: &CampaignState,
    batch_id: Option<String>,
    lane: &str,
) -> Result<String> {
    if let Some(batch_id) = batch_id {
        validate_batch_name(&batch_id)?;
        ensure!(
            campaign
                .batches
                .iter()
                .any(|batch| batch.batch_id == batch_id),
            "unknown campaign batch {batch_id}"
        );
        return Ok(batch_id);
    }
    campaign
        .batches
        .iter()
        .find(|batch| match lane {
            "procedural" => batch.procedural_written < batch.task_count,
            _ => batch.exported < batch.task_count,
        })
        .map(|batch| batch.batch_id.clone())
        .ok_or_else(|| anyhow::anyhow!("no remaining campaign batch is available for {lane}"))
}

pub(super) fn ensure_file_bytes(path: &Path, expected: &[u8], label: &str) -> Result<()> {
    let actual = fs::read(path)
        .with_context(|| format!("recoverable output {label} {} is missing", path.display()))?;
    ensure!(
        actual == expected,
        "existing output {label} {} differs from deterministic regeneration; refusing overwrite",
        path.display()
    );
    Ok(())
}

fn validate_output_root(output_root: &Path) -> Result<()> {
    let root_metadata = fs::symlink_metadata(output_root)
        .with_context(|| format!("output root {} does not exist", output_root.display()))?;
    ensure!(
        root_metadata.is_dir() && !root_metadata.file_type().is_symlink(),
        "output root must be a real directory"
    );
    Ok(())
}

fn recover_existing_output(
    final_dir: &Path,
    verify: impl FnOnce(&Path) -> Result<()>,
) -> Result<bool> {
    if !final_dir.exists() {
        return Ok(false);
    }
    let metadata = fs::symlink_metadata(final_dir)?;
    ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "existing output batch {} must be a real directory",
        final_dir.display()
    );
    verify(final_dir)?;
    Ok(true)
}

fn publish_new_output(
    output_root: &Path,
    final_dir: &Path,
    label: &str,
    write: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let stage_dir = output_root.join(format!(".{label}.tmp-{}", std::process::id()));
    ensure!(
        !stage_dir.exists(),
        "output staging directory {} already exists",
        stage_dir.display()
    );
    fs::create_dir(&stage_dir)?;
    if let Err(error) = write(&stage_dir) {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(error);
    }
    fs::rename(&stage_dir, final_dir).with_context(|| {
        format!(
            "failed to publish output batch {} atomically",
            final_dir.display()
        )
    })
}

pub(super) fn write_or_recover_output_batch(
    output_root: &Path,
    label: &str,
    write: impl FnOnce(&Path) -> Result<()>,
    verify: impl FnOnce(&Path) -> Result<()>,
) -> Result<PathBuf> {
    validate_batch_name(label)?;
    validate_output_root(output_root)?;
    let final_dir = output_root.join(label);
    if recover_existing_output(&final_dir, verify)? {
        return Ok(final_dir);
    }
    publish_new_output(output_root, &final_dir, label, write)?;
    Ok(final_dir)
}

pub(super) fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)
        .with_context(|| format!("failed to write {}", path.display()))
}

pub(super) fn serialize_jsonl<T: Serialize>(records: &[T]) -> Result<String> {
    let mut output = String::new();
    for record in records {
        output.push_str(&serde_json::to_string(record)?);
        output.push('\n');
    }
    Ok(output)
}

pub(super) fn run_id(config: &GenerationConfig, hashes: &InputHashes) -> String {
    sha256_hex(
        format!(
            "run-config:{}\ntemplate:{}\ntaxonomy:{}\ncontract:{}\nseed:{}\nprompt:{}\n",
            hashes.config_sha256,
            hashes.template_sha256,
            hashes.taxonomy_sha256,
            hashes.contract_sha256,
            config.seed,
            config.prompt_version
        )
        .as_bytes(),
    )
}
