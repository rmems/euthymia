use super::*;

fn validate_export_configuration(config: &GenerationConfig) -> Result<()> {
    ensure!(
        config.teacher.channel == "hyperagent_web",
        "export-web-tasks supports only the exact hyperagent_web channel; other teacher channels require separate reviewed infrastructure"
    );
    ensure!(
        config.teacher.provider != "owner_selected" && config.teacher.harness != "owner_selected",
        "teacher provider and harness must be explicitly owner-configured before task-pack export"
    );
    ensure!(
        config.teacher.transport == "manual_website",
        "hyperagent_web task-pack export requires manual_website transport"
    );
    Ok(())
}

fn validate_export_rights(
    config: &GenerationConfig,
    rights: &euthymia_generate::rights::LoadedRights,
) -> Result<()> {
    let channel_rights = rights
        .registry
        .require_generation(&config.teacher.channel)?;
    if let Some(expected) = channel_rights.expected_model_identity.as_deref() {
        ensure!(
            expected == config.teacher.model_identity,
            "rights registry expected model identity does not match the owner config"
        );
    }
    if let Some(expected) = channel_rights.expected_model_revision.as_deref() {
        ensure!(
            config.teacher.model_revision.as_deref() == Some(expected),
            "rights registry expected model revision does not match the owner config"
        );
    }
    Ok(())
}

fn record_duplicate_export(
    state_dir: &Path,
    campaign: &mut CampaignState,
    batch_id: &str,
    config: &GenerationConfig,
) -> Result<()> {
    record_retry_refusal(
        campaign,
        RetryRefusalInput {
            batch_id,
            operation: "web task-pack export",
            currency_unit: &config.budget.currency_unit,
            timestamp: &utc_now_timestamp(),
        },
    );
    save_campaign(state_dir, campaign)
}

struct ExportArtifacts {
    pack_bytes: Vec<u8>,
    instructions: String,
    run_bytes: Vec<u8>,
    reserved_microcredits: u64,
}

struct ExportRunFacts<'a> {
    campaign_id: &'a str,
    batch_id: &'a str,
    rights_sha256: &'a str,
    reserved_microcredits: u64,
}

fn export_artifacts(
    pack: &euthymia_generate::hyperagent_task::HyperagentTaskPack,
    facts: ExportRunFacts<'_>,
    max_input_bytes: usize,
) -> Result<ExportArtifacts> {
    let pack_bytes = serde_json::to_vec_pretty(pack)?;
    ensure!(
        pack_bytes.len() <= max_input_bytes,
        "serialized task pack is {} bytes, exceeding max_input_bytes {}",
        pack_bytes.len(),
        max_input_bytes
    );
    let instructions = download_instructions(pack);
    let run_bytes = serde_json::to_vec_pretty(&json!({
        "schema":"euthymia-web-export-run-v1",
        "campaign_id":facts.campaign_id,
        "batch_id":facts.batch_id,
        "task_pack_sha256":pack.pack_sha256,
        "task_count":pack.tasks.len(),
        "rights_registry_sha256":facts.rights_sha256,
        "reserved_microcredits":facts.reserved_microcredits,
        "live_generation_performed":false,
        "manual_web_remote_spend_limit":"local issuance control only; not a provider-side hard cap"
    }))?;
    Ok(ExportArtifacts {
        pack_bytes,
        instructions,
        run_bytes,
        reserved_microcredits: facts.reserved_microcredits,
    })
}

fn write_export_artifacts(
    output_root: &Path,
    batch_id: &str,
    artifacts: &ExportArtifacts,
) -> Result<PathBuf> {
    write_or_recover_output_batch(
        output_root,
        &format!("{batch_id}-export"),
        |output_dir| {
            fs::write(output_dir.join("task-pack.json"), &artifacts.pack_bytes)?;
            fs::write(
                output_dir.join("download-instructions.md"),
                &artifacts.instructions,
            )?;
            fs::write(output_dir.join("run.json"), &artifacts.run_bytes)?;
            Ok(())
        },
        |output_dir| {
            ensure_file_bytes(
                &output_dir.join("task-pack.json"),
                &artifacts.pack_bytes,
                "task pack",
            )?;
            ensure_file_bytes(
                &output_dir.join("download-instructions.md"),
                artifacts.instructions.as_bytes(),
                "download instructions",
            )?;
            ensure_file_bytes(
                &output_dir.join("run.json"),
                &artifacts.run_bytes,
                "export run report",
            )
        },
    )
}

struct ExportCommit<'a> {
    state_dir: &'a Path,
    pack: &'a euthymia_generate::hyperagent_task::HyperagentTaskPack,
    rights_sha256: &'a str,
    reserved_microcredits: u64,
}

fn commit_export_batch(
    campaign: &mut CampaignState,
    batch: &mut euthymia_generate::campaign::BatchState,
    commit: ExportCommit<'_>,
) -> Result<()> {
    for task in &mut batch.tasks {
        task.teacher_status = LaneStatus::Exported;
    }
    batch.exported_artifact_sha256 = Some(commit.pack.pack_sha256.clone());
    batch.export_reserve_microcredits = Some(commit.reserved_microcredits);
    batch.rights_snapshot_sha256 = Some(commit.rights_sha256.to_string());
    save_batch_progress(commit.state_dir, campaign, batch)
}

struct PreparedExport {
    campaign: CampaignState,
    batch: euthymia_generate::campaign::BatchState,
    batch_id: String,
    pack: euthymia_generate::hyperagent_task::HyperagentTaskPack,
    artifacts: ExportArtifacts,
    rights_sha256: String,
}

fn validated_export_context(
    args: &ExportWebArgs,
) -> Result<(
    GenerationConfig,
    CampaignState,
    euthymia_generate::plan::CampaignPlan,
    euthymia_generate::rights::LoadedRights,
)> {
    let (config, campaign, plan, _taxonomy) = load_campaign_context(&args.config, &args.state_dir)?;
    validate_export_configuration(&config)?;
    let rights = load_rights(&args.rights)?;
    validate_export_rights(&config, &rights)?;
    Ok((config, campaign, plan, rights))
}

fn select_export_batch(
    state_dir: &Path,
    campaign: &CampaignState,
    plan: &euthymia_generate::plan::CampaignPlan,
    requested: Option<String>,
) -> Result<(String, euthymia_generate::campaign::BatchState)> {
    let batch_id = select_batch(campaign, requested, "teacher")?;
    let batch = materialize_batch(state_dir, campaign, plan, &batch_id)?;
    Ok((batch_id, batch))
}

struct CheckedExportInput<'a> {
    config: &'a GenerationConfig,
    batch: &'a euthymia_generate::campaign::BatchState,
    plan: &'a euthymia_generate::plan::CampaignPlan,
    batch_id: &'a str,
    rights_sha256: &'a str,
}

fn checked_export_artifacts(
    campaign: &mut CampaignState,
    input: CheckedExportInput<'_>,
) -> Result<(
    euthymia_generate::hyperagent_task::HyperagentTaskPack,
    ExportArtifacts,
)> {
    let slots = input
        .plan
        .slots(input.batch.slot_start, input.batch.slot_end)?;
    let pack = build_task_pack(input.config, &campaign.campaign_id, input.batch_id, &slots)?;
    validate_task_pack(&pack, input.config.limits.max_task_bytes)?;
    let reserved = reserve_export_budget(campaign, input.config, input.batch_id, pack.tasks.len())?;
    let artifacts = export_artifacts(
        &pack,
        ExportRunFacts {
            campaign_id: &campaign.campaign_id,
            batch_id: input.batch_id,
            rights_sha256: input.rights_sha256,
            reserved_microcredits: reserved,
        },
        input.config.limits.max_input_bytes,
    )?;
    Ok((pack, artifacts))
}

fn prepare_export(args: &ExportWebArgs) -> Result<PreparedExport> {
    let (config, mut campaign, plan, rights) = validated_export_context(args)?;
    let (batch_id, batch) =
        select_export_batch(&args.state_dir, &campaign, &plan, args.batch_id.clone())?;
    if batch.exported_artifact_sha256.is_some() {
        record_duplicate_export(&args.state_dir, &mut campaign, &batch_id, &config)?;
        bail!("batch {batch_id} already has an exported task pack; refusing duplicate issuance");
    }
    let (pack, artifacts) = checked_export_artifacts(
        &mut campaign,
        CheckedExportInput {
            config: &config,
            batch: &batch,
            plan: &plan,
            batch_id: &batch_id,
            rights_sha256: &rights.sha256,
        },
    )?;
    Ok(PreparedExport {
        campaign,
        batch,
        batch_id,
        pack,
        artifacts,
        rights_sha256: rights.sha256,
    })
}

pub(super) fn export_web_tasks_command(args: ExportWebArgs) -> Result<()> {
    let state_dir = args.state_dir.clone();
    let output_root = args.output_root.clone();
    let mut prepared = prepare_export(&args)?;
    write_export_artifacts(&output_root, &prepared.batch_id, &prepared.artifacts)?;
    commit_export_batch(
        &mut prepared.campaign,
        &mut prepared.batch,
        ExportCommit {
            state_dir: &state_dir,
            pack: &prepared.pack,
            rights_sha256: &prepared.rights_sha256,
            reserved_microcredits: prepared.artifacts.reserved_microcredits,
        },
    )?;
    println!(
        "exported {} manual web tasks for {}; pack_sha256={}; no live generation performed",
        prepared.pack.tasks.len(),
        prepared.batch_id,
        prepared.pack.pack_sha256
    );
    Ok(())
}
