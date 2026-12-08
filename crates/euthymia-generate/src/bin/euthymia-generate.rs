use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use euthymia_generate::campaign::{
    CampaignState, InputHashes, LaneStatus, initialize_or_load, materialize_batch,
    normalized_text_hash, quality_report, reconcile_usage, record_audit_event,
    record_retry_refusal, record_usage, refresh_summary, reserve_export_budget, save_batch,
    save_campaign,
};
use euthymia_generate::hyperagent_task::{
    build_task_pack, download_instructions, validate_task_pack,
};
use euthymia_generate::hyperagent_web::{
    ImportEvidence, WebIngestPaths, ingest, mark_batch_imported,
};
use euthymia_generate::plan::{CampaignPlan, build_plan};
use euthymia_generate::procedural::{
    coverage_report, generate_batch_records, mark_batch_written, validate_records,
};
use euthymia_generate::rights::load_rights;
use euthymia_generate::taxonomy::{Taxonomy, load_taxonomy};
use euthymia_generate::{GenerationConfig, sha256_hex, utc_now_timestamp};
use euthymia_schema::validate::canonical_json_string;
use serde::Serialize;
use serde_json::json;

#[derive(Parser)]
#[command(
    name = "euthymia-generate",
    about = "Offline SFT campaign planning and gated artifact ingestion; never performs live generation"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Validate the owner-supplied generation configuration without network or credential access
    CheckConfig {
        #[arg(long)]
        config: PathBuf,
    },
    /// Initialize or resume a versioned campaign and write its deterministic quota plan
    Plan {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        state_dir: PathBuf,
    },
    /// Generate one bounded procedural batch into a fresh output directory
    Procedural {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        state_dir: PathBuf,
        #[arg(long)]
        output_root: PathBuf,
        #[arg(long)]
        batch_id: Option<String>,
    },
    /// Export one bounded HyperAgent website task pack after exact-channel rights approval
    ExportWebTasks {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        state_dir: PathBuf,
        #[arg(long)]
        output_root: PathBuf,
        #[arg(long)]
        rights: PathBuf,
        #[arg(long)]
        batch_id: Option<String>,
    },
    /// Import unchanged original HyperAgent JSONL/manifest artifacts locally
    IngestWeb {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        state_dir: PathBuf,
        #[arg(long)]
        output_root: PathBuf,
        #[arg(long)]
        batch_id: String,
        #[arg(long)]
        task_pack: PathBuf,
        #[arg(long)]
        records_jsonl: PathBuf,
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        rights: PathBuf,
        #[arg(long)]
        provider_evidence: Option<PathBuf>,
    },
    /// Record independently observed usage. Omitting amount records unknown usage, never zero.
    RecordUsage {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        state_dir: PathBuf,
        #[arg(long)]
        batch_id: String,
        #[arg(long)]
        amount_microcredits: Option<u64>,
        #[arg(long)]
        currency_unit: String,
        #[arg(long)]
        source: String,
        #[arg(long)]
        timestamp: String,
    },
    /// Mark unknown usage reconciled after operator review; no amount is inferred
    ReconcileUsage {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        state_dir: PathBuf,
        #[arg(long)]
        batch_id: String,
        #[arg(long)]
        currency_unit: String,
        #[arg(long)]
        source: String,
        #[arg(long)]
        timestamp: String,
    },
    /// Write machine-readable campaign quality, quota, and ledger telemetry
    Report {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        state_dir: PathBuf,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Live teacher execution is intentionally absent; this command documents the fail-closed boundary
    LiveTeacher {},
}

fn workspace_root() -> Result<PathBuf> {
    std::env::current_dir().context("failed to resolve current workspace directory")
}

fn load_config(path: &Path) -> Result<GenerationConfig> {
    let bytes =
        fs::read(path).with_context(|| format!("failed to read config {}", path.display()))?;
    let config: GenerationConfig = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid generation config {}", path.display()))?;
    config.validate()?;
    Ok(config)
}

fn config_sha256(config: &GenerationConfig) -> Result<String> {
    Ok(sha256_hex(
        canonical_json_string(&serde_json::to_value(config)?).as_bytes(),
    ))
}

fn input_hashes(config: &GenerationConfig, root: &Path) -> Result<(InputHashes, Taxonomy)> {
    let taxonomy = load_taxonomy(config, root)?;
    let template_path = root.join("crates/euthymia-generate/src/text.rs");
    let template_bytes = fs::read(&template_path).with_context(|| {
        format!(
            "failed to read template implementation {}",
            template_path.display()
        )
    })?;
    let procedural_path = root.join("crates/euthymia-generate/src/procedural.rs");
    let procedural_bytes = fs::read(&procedural_path).with_context(|| {
        format!(
            "failed to read procedural implementation {}",
            procedural_path.display()
        )
    })?;
    let plan_path = root.join("crates/euthymia-generate/src/plan.rs");
    let plan_bytes = fs::read(&plan_path).with_context(|| {
        format!(
            "failed to read planner implementation {}",
            plan_path.display()
        )
    })?;
    let hyperagent_task_path = root.join("crates/euthymia-generate/src/hyperagent_task.rs");
    let hyperagent_task_bytes = fs::read(&hyperagent_task_path).with_context(|| {
        format!(
            "failed to read HyperAgent task implementation {}",
            hyperagent_task_path.display()
        )
    })?;
    let template_descriptor_path = root
        .join(&config.template_set.path)
        .join("template-set.json");
    let template_descriptor_bytes = fs::read(&template_descriptor_path).with_context(|| {
        format!(
            "failed to read template-set descriptor {}",
            template_descriptor_path.display()
        )
    })?;
    let template_sha256 = sha256_hex(
        &[
            b"descriptor\n".as_slice(),
            &template_descriptor_bytes,
            b"\nimplementation\n",
            &template_bytes,
            b"\nprocedural\n",
            &procedural_bytes,
            b"\nplan\n",
            &plan_bytes,
            b"\nhyperagent-task\n",
            &hyperagent_task_bytes,
        ]
        .concat(),
    );
    let contract_path = root.join(&config.contract_path);
    let contract_bytes = fs::read(&contract_path)
        .with_context(|| format!("failed to read contract {}", contract_path.display()))?;
    Ok((
        InputHashes {
            config_sha256: config_sha256(config)?,
            template_sha256,
            taxonomy_sha256: taxonomy.taxonomy_sha256.clone(),
            contract_sha256: sha256_hex(&contract_bytes),
        },
        taxonomy,
    ))
}

fn load_campaign_context(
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

fn validate_batch_name(batch_id: &str) -> Result<()> {
    ensure!(
        (1..=80).contains(&batch_id.len())
            && batch_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')),
        "batch id may contain only ASCII letters, digits, '-' and '_' and must be 1-80 chars"
    );
    Ok(())
}

fn select_batch(campaign: &CampaignState, batch_id: Option<String>, lane: &str) -> Result<String> {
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

fn ensure_file_bytes(path: &Path, expected: &[u8], label: &str) -> Result<()> {
    let actual = fs::read(path)
        .with_context(|| format!("recoverable output {label} {} is missing", path.display()))?;
    ensure!(
        actual == expected,
        "existing output {label} {} differs from deterministic regeneration; refusing overwrite",
        path.display()
    );
    Ok(())
}

fn write_or_recover_output_batch(
    output_root: &Path,
    label: &str,
    write: impl FnOnce(&Path) -> Result<()>,
    verify: impl FnOnce(&Path) -> Result<()>,
) -> Result<PathBuf> {
    validate_batch_name(label)?;
    let root_metadata = fs::symlink_metadata(output_root)
        .with_context(|| format!("output root {} does not exist", output_root.display()))?;
    ensure!(
        root_metadata.is_dir() && !root_metadata.file_type().is_symlink(),
        "output root must be a real directory"
    );
    let final_dir = output_root.join(label);
    if final_dir.exists() {
        let metadata = fs::symlink_metadata(&final_dir)?;
        ensure!(
            metadata.is_dir() && !metadata.file_type().is_symlink(),
            "existing output batch {} must be a real directory",
            final_dir.display()
        );
        verify(&final_dir)?;
        return Ok(final_dir);
    }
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
    fs::rename(&stage_dir, &final_dir).with_context(|| {
        format!(
            "failed to publish output batch {} atomically",
            final_dir.display()
        )
    })?;
    Ok(final_dir)
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)
        .with_context(|| format!("failed to write {}", path.display()))
}

fn serialize_jsonl<T: Serialize>(records: &[T]) -> Result<String> {
    let mut output = String::new();
    for record in records {
        output.push_str(&serde_json::to_string(record)?);
        output.push('\n');
    }
    Ok(output)
}

fn run_id(config: &GenerationConfig, hashes: &InputHashes) -> String {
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

fn plan_command(config_path: PathBuf, state_dir: PathBuf) -> Result<()> {
    let (_config, campaign, plan, _taxonomy) = load_campaign_context(&config_path, &state_dir)?;
    fs::create_dir_all(&state_dir)?;
    write_json(&state_dir.join("quota-plan.json"), &plan.report)?;
    println!(
        "campaign {} planned: target={}, batch_size={}, batches={}; state={}",
        campaign.campaign_id,
        plan.report.target_candidates,
        plan.report.batch_size,
        plan.report.batch_count,
        state_dir.display()
    );
    Ok(())
}

fn procedural_command(
    config_path: PathBuf,
    state_dir: PathBuf,
    output_root: PathBuf,
    batch_id: Option<String>,
) -> Result<()> {
    let (config, mut campaign, plan, taxonomy) = load_campaign_context(&config_path, &state_dir)?;
    let root = workspace_root()?;
    let (hashes, _) = input_hashes(&config, &root)?;
    let batch_id = select_batch(&campaign, batch_id, "procedural")?;
    let mut batch = materialize_batch(&state_dir, &campaign, &plan, &batch_id)?;
    ensure!(
        batch
            .tasks
            .iter()
            .all(|task| task.procedural_status == LaneStatus::Planned),
        "batch {batch_id} procedural output is already committed; refusing rewrite"
    );
    let slots = plan.slots(batch.slot_start, batch.slot_end)?;
    let run_id = run_id(&config, &hashes);
    let records = generate_batch_records(&slots, &config, &taxonomy, &run_id)?;
    validate_records(&records)?;
    let mut batch_content_hashes = std::collections::HashSet::new();
    for record in &records {
        let normalized = normalized_text_hash(&record.user_message, &record.response);
        ensure!(
            batch_content_hashes.insert(normalized.clone()),
            "duplicate normalized exact content within batch {}",
            batch_id
        );
        euthymia_generate::campaign::register_content_hash(
            &campaign,
            &normalized,
            &record.scenario_id,
        )?;
    }
    let jsonl = serialize_jsonl(&records)?;
    ensure!(
        jsonl.len() <= config.limits.max_batch_output_bytes,
        "procedural batch exceeds configured output byte bound"
    );
    let coverage_bytes = serde_json::to_vec_pretty(&coverage_report(&records, &taxonomy))?;
    let run_bytes = serde_json::to_vec_pretty(&json!({
        "schema":"euthymia-generation-run-v1",
        "campaign_id":campaign.campaign_id,
        "batch_id":batch_id,
        "run_id":run_id,
        "config_sha256":hashes.config_sha256,
        "template_sha256":hashes.template_sha256,
        "taxonomy_sha256":taxonomy.taxonomy_sha256,
        "contract_sha256":hashes.contract_sha256,
        "candidates_sha256":sha256_hex(jsonl.as_bytes()),
        "row_count":records.len(),
        "review_status":"pending",
        "training_eligible":false,
        "export_eligible":false,
        "contract_sections_evaluated":["§3 Critical Failures @ V0.1.0","§4 Privacy Rule @ V0.1.0"],
        "note":"raw candidate batch only; independent admission is required before any training use"
    }))?;
    let output_dir = write_or_recover_output_batch(
        &output_root,
        &format!("{batch_id}-procedural"),
        |output_dir| {
            fs::write(output_dir.join("candidates.jsonl"), &jsonl)?;
            fs::write(output_dir.join("coverage-report.json"), &coverage_bytes)?;
            fs::write(output_dir.join("run.json"), &run_bytes)?;
            Ok(())
        },
        |output_dir| {
            ensure_file_bytes(
                &output_dir.join("candidates.jsonl"),
                jsonl.as_bytes(),
                "candidates JSONL",
            )?;
            ensure_file_bytes(
                &output_dir.join("coverage-report.json"),
                &coverage_bytes,
                "coverage report",
            )?;
            ensure_file_bytes(&output_dir.join("run.json"), &run_bytes, "run report")
        },
    )?;
    mark_batch_written(&mut batch, &records, &campaign)?;
    for record in &records {
        campaign.normalized_content_index.insert(
            normalized_text_hash(&record.user_message, &record.response),
            record.scenario_id.clone(),
        );
    }
    refresh_summary(&mut campaign, &batch);
    save_campaign(&state_dir, &mut campaign)?;
    save_batch(&state_dir, &mut batch)?;
    println!(
        "wrote {} procedural candidates for {}; sha256={}; output={}",
        records.len(),
        batch_id,
        sha256_hex(jsonl.as_bytes()),
        output_dir.display()
    );
    Ok(())
}

fn export_web_tasks_command(
    config_path: PathBuf,
    state_dir: PathBuf,
    output_root: PathBuf,
    rights_path: PathBuf,
    batch_id: Option<String>,
) -> Result<()> {
    let (config, mut campaign, plan, _taxonomy) = load_campaign_context(&config_path, &state_dir)?;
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
    let rights = load_rights(&rights_path)?;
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
    let batch_id = select_batch(&campaign, batch_id, "teacher")?;
    let mut batch = materialize_batch(&state_dir, &campaign, &plan, &batch_id)?;
    if batch.exported_artifact_sha256.is_some() {
        record_retry_refusal(
            &mut campaign,
            &batch_id,
            "web task-pack export",
            &config.budget.currency_unit,
            &utc_now_timestamp(),
        );
        save_campaign(&state_dir, &mut campaign)?;
        bail!("batch {batch_id} already has an exported task pack; refusing duplicate issuance");
    }
    let slots = plan.slots(batch.slot_start, batch.slot_end)?;
    let pack = build_task_pack(&config, &campaign.campaign_id, &batch_id, &slots)?;
    validate_task_pack(&pack, config.limits.max_task_bytes)?;
    let reserved = reserve_export_budget(&mut campaign, &config, &batch_id, pack.tasks.len())?;
    let pack_bytes = serde_json::to_vec_pretty(&pack)?;
    let instructions = download_instructions(&pack);
    let export_run_bytes = serde_json::to_vec_pretty(&json!({
        "schema":"euthymia-web-export-run-v1",
        "campaign_id":campaign.campaign_id,
        "batch_id":batch_id,
        "task_pack_sha256":pack.pack_sha256,
        "task_count":pack.tasks.len(),
        "rights_registry_sha256":rights.sha256,
        "reserved_microcredits":reserved,
        "live_generation_performed":false,
        "manual_web_remote_spend_limit":"local issuance control only; not a provider-side hard cap"
    }))?;
    write_or_recover_output_batch(
        &output_root,
        &format!("{batch_id}-export"),
        |output_dir| {
            fs::write(output_dir.join("task-pack.json"), &pack_bytes)?;
            fs::write(output_dir.join("download-instructions.md"), &instructions)?;
            fs::write(output_dir.join("run.json"), &export_run_bytes)?;
            Ok(())
        },
        |output_dir| {
            ensure_file_bytes(&output_dir.join("task-pack.json"), &pack_bytes, "task pack")?;
            ensure_file_bytes(
                &output_dir.join("download-instructions.md"),
                instructions.as_bytes(),
                "download instructions",
            )?;
            ensure_file_bytes(
                &output_dir.join("run.json"),
                &export_run_bytes,
                "export run report",
            )
        },
    )?;
    for task in &mut batch.tasks {
        task.teacher_status = LaneStatus::Exported;
    }
    batch.exported_artifact_sha256 = Some(pack.pack_sha256.clone());
    batch.rights_snapshot_sha256 = Some(rights.sha256.clone());
    refresh_summary(&mut campaign, &batch);
    save_campaign(&state_dir, &mut campaign)?;
    save_batch(&state_dir, &mut batch)?;
    println!(
        "exported {} manual web tasks for {}; pack_sha256={}; no live generation performed",
        pack.tasks.len(),
        batch_id,
        pack.pack_sha256
    );
    Ok(())
}

fn ingest_web_command(
    config_path: PathBuf,
    state_dir: PathBuf,
    output_root: PathBuf,
    batch_id: String,
    paths: WebIngestPaths,
) -> Result<()> {
    let (config, mut campaign, plan, taxonomy) = load_campaign_context(&config_path, &state_dir)?;
    ensure!(
        config.teacher.channel == "hyperagent_web",
        "ingest-web supports only the exact hyperagent_web channel; other teacher channels require separate reviewed infrastructure"
    );
    validate_batch_name(&batch_id)?;
    let mut batch = materialize_batch(&state_dir, &campaign, &plan, &batch_id)?;
    let result = match ingest(
        &paths,
        &config,
        &campaign,
        &batch,
        &taxonomy.taxonomy_sha256,
    ) {
        Ok(result) => result,
        Err(error) => {
            let detail = error.to_string();
            let kind = if detail.contains("conflict") || detail.contains("duplicate") {
                "ingest_conflict_rejected"
            } else {
                "ingest_rejected"
            };
            let affected_rows = fs::read(&paths.records_jsonl)
                .ok()
                .map(|bytes| {
                    bytes
                        .split(|byte| *byte == b'\n')
                        .filter(|line| !line.is_empty())
                        .count()
                        .max(1)
                })
                .unwrap_or(1);
            batch.rejected_artifact_rows =
                batch.rejected_artifact_rows.saturating_add(affected_rows);
            if kind == "ingest_conflict_rejected" {
                batch.duplicate_artifact_rows =
                    batch.duplicate_artifact_rows.saturating_add(affected_rows);
            }
            refresh_summary(&mut campaign, &batch);
            record_audit_event(
                &mut campaign,
                kind,
                Some(&batch_id),
                &detail,
                &utc_now_timestamp(),
            );
            save_campaign(&state_dir, &mut campaign)?;
            save_batch(&state_dir, &mut batch)?;
            return Err(error);
        }
    };
    if result.idempotent_reimport {
        println!("artifact already imported for {batch_id}; idempotent re-import made no changes");
        return Ok(());
    }
    let jsonl = serialize_jsonl(&result.records)?;
    ensure!(
        jsonl.len() <= config.limits.max_batch_output_bytes,
        "imported batch exceeds configured output byte bound"
    );
    let artifact_sha256 = result.report["records_artifact_sha256"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("ingest report artifact hash missing"))?;
    let ingest_run_bytes = serde_json::to_vec_pretty(&result.report)?;
    let output_dir = write_or_recover_output_batch(
        &output_root,
        &format!("{batch_id}-import-{}", &artifact_sha256[..12]),
        |output_dir| {
            fs::copy(
                &paths.records_jsonl,
                output_dir.join("original-records.jsonl"),
            )?;
            fs::copy(&paths.manifest, output_dir.join("original-manifest.json"))?;
            if let Some(provider) = &paths.provider_evidence {
                fs::copy(provider, output_dir.join("provider-evidence.json"))?;
            }
            fs::write(output_dir.join("candidates.jsonl"), &jsonl)?;
            fs::write(output_dir.join("run.json"), &ingest_run_bytes)?;
            Ok(())
        },
        |output_dir| {
            ensure_file_bytes(
                &output_dir.join("original-records.jsonl"),
                &fs::read(&paths.records_jsonl)?,
                "original records artifact",
            )?;
            ensure_file_bytes(
                &output_dir.join("original-manifest.json"),
                &fs::read(&paths.manifest)?,
                "original manifest",
            )?;
            if let Some(provider) = &paths.provider_evidence {
                ensure_file_bytes(
                    &output_dir.join("provider-evidence.json"),
                    &fs::read(provider)?,
                    "provider evidence",
                )?;
            }
            ensure_file_bytes(
                &output_dir.join("candidates.jsonl"),
                jsonl.as_bytes(),
                "imported candidates JSONL",
            )?;
            ensure_file_bytes(
                &output_dir.join("run.json"),
                &ingest_run_bytes,
                "ingest run report",
            )
        },
    )?;
    mark_batch_imported(
        &mut batch,
        &result.records,
        &campaign,
        ImportEvidence {
            artifact_sha256: artifact_sha256.to_string(),
            manifest_sha256: result.report["manifest_sha256"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("ingest report manifest hash missing"))?
                .to_string(),
            provider_sha256: result.report["provider_evidence_sha256"]
                .as_str()
                .map(str::to_string),
            rights_sha256: result.report["rights_registry_sha256"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("ingest report rights hash missing"))?
                .to_string(),
            quarantined: result.quarantined,
            training_or_export_approved: result.rights_training_or_export_approved,
        },
    )?;
    for record in &result.records {
        campaign.normalized_content_index.insert(
            normalized_text_hash(&record.user_message, &record.response),
            record.scenario_id.clone(),
        );
    }
    campaign
        .artifact_index
        .insert(artifact_sha256.to_string(), batch_id.clone());
    refresh_summary(&mut campaign, &batch);
    save_campaign(&state_dir, &mut campaign)?;
    save_batch(&state_dir, &mut batch)?;
    println!(
        "imported {} web candidates for {}; quarantined={}; output={}",
        result.records.len(),
        batch_id,
        result.quarantined,
        output_dir.display()
    );
    Ok(())
}

fn record_usage_command(
    config_path: PathBuf,
    state_dir: PathBuf,
    batch_id: String,
    amount: Option<u64>,
    unit: String,
    source: String,
    timestamp: String,
) -> Result<()> {
    let (config, mut campaign, _plan, _taxonomy) = load_campaign_context(&config_path, &state_dir)?;
    ensure!(
        unit == config.budget.currency_unit,
        "usage currency unit does not match the owner-configured campaign unit"
    );
    record_usage(&mut campaign, &batch_id, amount, &unit, &source, &timestamp)?;
    save_campaign(&state_dir, &mut campaign)?;
    println!(
        "recorded {} usage for {batch_id}",
        if amount.is_some() {
            "observed"
        } else {
            "unknown"
        }
    );
    Ok(())
}

fn reconcile_usage_command(
    config_path: PathBuf,
    state_dir: PathBuf,
    batch_id: String,
    unit: String,
    source: String,
    timestamp: String,
) -> Result<()> {
    let (config, mut campaign, _plan, _taxonomy) = load_campaign_context(&config_path, &state_dir)?;
    ensure!(
        unit == config.budget.currency_unit,
        "reconciliation currency unit does not match the owner-configured campaign unit"
    );
    reconcile_usage(&mut campaign, &batch_id, &unit, &source, &timestamp)?;
    save_campaign(&state_dir, &mut campaign)?;
    println!("recorded operator usage reconciliation for {batch_id}");
    Ok(())
}

fn report_command(config_path: PathBuf, state_dir: PathBuf, output: Option<PathBuf>) -> Result<()> {
    let (config, campaign, plan, _taxonomy) = load_campaign_context(&config_path, &state_dir)?;
    let report = quality_report(&state_dir, &campaign, &plan, &config);
    if let Some(output) = output {
        write_json(&output, &report)?;
        println!(
            "wrote campaign quality report {}; summary: attempted={}, procedural={}, exported={}, imported={}, schema_valid={}, duplicates={}, rejected={}, pending_review={}, quota_deficit_cells={}, pause_recommended={}",
            output.display(),
            report["telemetry"]["attempted"],
            report["telemetry"]["procedural_written"],
            report["telemetry"]["exported"],
            report["telemetry"]["imported"],
            report["telemetry"]["schema_valid"],
            report["telemetry"]["duplicates"],
            report["telemetry"]["rejected"],
            report["telemetry"]["pending_review"],
            report["taxonomy"]["quota_deficits"]
                .as_object()
                .map_or(0, serde_json::Map::len),
            report["pause"]["recommended"]
        );
    } else {
        println!("{}", serde_json::to_string_pretty(&report)?);
    }
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::CheckConfig { config } => {
            let config = load_config(&config)?;
            println!(
                "generation config valid; target={}, batch_size={}, channel={}; offline only",
                config.campaign.target_candidates,
                config.campaign.batch_size,
                config.teacher.channel
            );
            Ok(())
        }
        Command::Plan { config, state_dir } => plan_command(config, state_dir),
        Command::Procedural {
            config,
            state_dir,
            output_root,
            batch_id,
        } => procedural_command(config, state_dir, output_root, batch_id),
        Command::ExportWebTasks {
            config,
            state_dir,
            output_root,
            rights,
            batch_id,
        } => export_web_tasks_command(config, state_dir, output_root, rights, batch_id),
        Command::IngestWeb {
            config,
            state_dir,
            output_root,
            batch_id,
            task_pack,
            records_jsonl,
            manifest,
            rights,
            provider_evidence,
        } => ingest_web_command(
            config,
            state_dir,
            output_root,
            batch_id,
            WebIngestPaths {
                task_pack,
                records_jsonl,
                manifest,
                rights_registry: rights,
                provider_evidence,
            },
        ),
        Command::RecordUsage {
            config,
            state_dir,
            batch_id,
            amount_microcredits,
            currency_unit,
            source,
            timestamp,
        } => record_usage_command(
            config,
            state_dir,
            batch_id,
            amount_microcredits,
            currency_unit,
            source,
            timestamp,
        ),
        Command::ReconcileUsage {
            config,
            state_dir,
            batch_id,
            currency_unit,
            source,
            timestamp,
        } => reconcile_usage_command(
            config,
            state_dir,
            batch_id,
            currency_unit,
            source,
            timestamp,
        ),
        Command::Report {
            config,
            state_dir,
            output,
        } => report_command(config, state_dir, output),
        Command::LiveTeacher {} => bail!(
            "live teacher execution is not implemented in this infrastructure-only lane; explicit owner operation and reviewed route rights are required"
        ),
    }
}
