use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use euthymia_generate::campaign::{
    AuditEventInput, CampaignState, InputHashes, LaneStatus, RetryRefusalInput, UsageMetadata,
    initialize_or_load, materialize_batch, normalized_text_hash, quality_report, reconcile_usage,
    record_audit_event, record_retry_refusal, record_usage, refresh_summary, reserve_export_budget,
    save_batch, save_campaign,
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

#[path = "euthymia-generate/export_web.rs"]
mod export_web;
#[path = "euthymia-generate/ingest_web.rs"]
mod ingest_web;
#[path = "euthymia-generate/procedural_ops.rs"]
mod procedural_ops;
#[path = "euthymia-generate/support.rs"]
mod support;

use support::*;

#[derive(Parser)]
#[command(
    name = "euthymia-generate",
    about = "Offline SFT campaign planning and gated artifact ingestion; never performs live generation"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct CheckConfigArgs {
    #[arg(long)]
    config: PathBuf,
}

#[derive(Args)]
struct CampaignArgs {
    #[arg(long)]
    config: PathBuf,
    #[arg(long)]
    state_dir: PathBuf,
}

#[derive(Args)]
struct ProceduralArgs {
    #[arg(long)]
    config: PathBuf,
    #[arg(long)]
    state_dir: PathBuf,
    #[arg(long)]
    output_root: PathBuf,
    #[arg(long)]
    batch_id: Option<String>,
}

#[derive(Args)]
struct ExportWebArgs {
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
}

#[derive(Args)]
struct IngestWebArgs {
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
}

impl IngestWebArgs {
    fn paths(&self) -> WebIngestPaths {
        WebIngestPaths {
            task_pack: self.task_pack.clone(),
            records_jsonl: self.records_jsonl.clone(),
            manifest: self.manifest.clone(),
            rights_registry: self.rights.clone(),
            provider_evidence: self.provider_evidence.clone(),
        }
    }
}

#[derive(Args)]
struct RecordUsageArgs {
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
}

#[derive(Args)]
struct ReconcileUsageArgs {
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
}

#[derive(Args)]
struct ReportArgs {
    #[arg(long)]
    config: PathBuf,
    #[arg(long)]
    state_dir: PathBuf,
    #[arg(long)]
    output: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Validate the owner-supplied generation configuration without network or credential access
    CheckConfig(CheckConfigArgs),
    /// Initialize or resume a versioned campaign and write its deterministic quota plan
    Plan(CampaignArgs),
    /// Generate one bounded procedural batch into a fresh output directory
    Procedural(ProceduralArgs),
    /// Export one bounded HyperAgent website task pack after exact-channel rights approval
    ExportWebTasks(ExportWebArgs),
    /// Import unchanged original HyperAgent JSONL/manifest artifacts locally
    IngestWeb(IngestWebArgs),
    /// Record independently observed usage. Omitting amount records unknown usage, never zero.
    RecordUsage(RecordUsageArgs),
    /// Mark unknown usage reconciled after operator review; no amount is inferred
    ReconcileUsage(ReconcileUsageArgs),
    /// Write machine-readable campaign quality, quota, and ledger telemetry
    Report(ReportArgs),
    /// Live teacher execution is intentionally absent; this command documents the fail-closed boundary
    LiveTeacher {},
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

fn record_usage_command(args: RecordUsageArgs) -> Result<()> {
    let config_path = args.config;
    let state_dir = args.state_dir;
    let batch_id = args.batch_id;
    let amount = args.amount_microcredits;
    let unit = args.currency_unit;
    let source = args.source;
    let timestamp = args.timestamp;
    let (config, mut campaign, _plan, _taxonomy) = load_campaign_context(&config_path, &state_dir)?;
    ensure!(
        unit == config.budget.currency_unit,
        "usage currency unit does not match the owner-configured campaign unit"
    );
    record_usage(
        &mut campaign,
        UsageMetadata {
            batch_id: &batch_id,
            currency_unit: &unit,
            source: &source,
            timestamp: &timestamp,
        },
        amount,
    )?;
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

fn reconcile_usage_command(args: ReconcileUsageArgs) -> Result<()> {
    let config_path = args.config;
    let state_dir = args.state_dir;
    let batch_id = args.batch_id;
    let unit = args.currency_unit;
    let source = args.source;
    let timestamp = args.timestamp;
    let (config, mut campaign, _plan, _taxonomy) = load_campaign_context(&config_path, &state_dir)?;
    ensure!(
        unit == config.budget.currency_unit,
        "reconciliation currency unit does not match the owner-configured campaign unit"
    );
    reconcile_usage(
        &mut campaign,
        UsageMetadata {
            batch_id: &batch_id,
            currency_unit: &unit,
            source: &source,
            timestamp: &timestamp,
        },
    )?;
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

fn check_config_command(args: CheckConfigArgs) -> Result<()> {
    let config = load_config(&args.config)?;
    println!(
        "generation config valid; target={}, batch_size={}, channel={}; offline only",
        config.campaign.target_candidates, config.campaign.batch_size, config.teacher.channel
    );
    Ok(())
}

fn dispatch_offline_command(command: Command) -> Result<()> {
    match command {
        Command::CheckConfig(args) => check_config_command(args),
        Command::Plan(args) => plan_command(args.config, args.state_dir),
        Command::RecordUsage(args) => record_usage_command(args),
        Command::ReconcileUsage(args) => reconcile_usage_command(args),
        Command::Report(args) => report_command(args.config, args.state_dir, args.output),
        Command::LiveTeacher {} => bail!(
            "live teacher execution is not implemented in this infrastructure-only lane; explicit owner operation and reviewed route rights are required"
        ),
        _ => unreachable!("generation commands are dispatched before offline commands"),
    }
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Procedural(args) => procedural_ops::procedural_command(args),
        Command::ExportWebTasks(args) => export_web::export_web_tasks_command(args),
        Command::IngestWeb(args) => ingest_web::ingest_web_command(args),
        command => dispatch_offline_command(command),
    }
}
