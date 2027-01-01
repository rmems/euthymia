use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use euthymia_generate::campaign::{
    AuditEventInput, CampaignLock, CampaignState, InputHashes, LaneStatus, RetryRefusalInput,
    UsageMetadata, initialize_or_load, lock_campaign, materialize_batch, normalized_text_hash,
    quality_report, reconcile_usage, record_audit_event, record_retry_refusal, record_usage,
    reserve_export_budget, save_batch_progress, save_campaign,
};
use euthymia_generate::hyperagent::{
    HyperagentIngestPaths, ImportEvidence, ingest, mark_batch_imported,
};
use euthymia_generate::hyperagent_task::{
    build_task_pack, download_instructions, validate_task_pack,
};
use euthymia_generate::plan::{CampaignPlan, build_plan};
use euthymia_generate::procedural::{
    coverage_report, diversity_report, generate_batch_records, mark_batch_written, validate_records,
};
use euthymia_generate::rights::load_rights;
use euthymia_generate::taxonomy::{Taxonomy, load_taxonomy};
use euthymia_generate::{GenerationConfig, sha256_hex, utc_now_timestamp};
use euthymia_schema::validate::canonical_json_string;
use serde::Serialize;
use serde_json::json;

#[path = "euthymia-generate/expanded_ops.rs"]
mod expanded_ops;
#[path = "euthymia-generate/export_hyperagent.rs"]
mod export_hyperagent;
#[path = "euthymia-generate/ingest_hyperagent.rs"]
mod ingest_hyperagent;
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
struct ExportHyperagentArgs {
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
struct IngestHyperagentArgs {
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

impl IngestHyperagentArgs {
    fn paths(&self) -> HyperagentIngestPaths {
        HyperagentIngestPaths {
            task_pack: self.task_pack.clone(),
            records_jsonl: self.records_jsonl.clone(),
            manifest: self.manifest.clone(),
            rights_registry: self.rights.clone(),
            provider_evidence: self.provider_evidence.clone(),
        }
    }
}

#[derive(Args)]
struct UsageCommonArgs {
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
struct RecordUsageArgs {
    #[command(flatten)]
    common: UsageCommonArgs,
    #[arg(long)]
    amount_microcredits: Option<u64>,
}

#[derive(Args)]
struct ReconcileUsageArgs {
    #[command(flatten)]
    common: UsageCommonArgs,
}

#[derive(Args)]
struct ExpandedPlanArgs {
    #[arg(long)]
    config: PathBuf,
    #[arg(long)]
    state_dir: PathBuf,
    #[arg(long)]
    authorization: Option<PathBuf>,
}

#[derive(Args)]
struct ExpandedReportArgs {
    #[arg(long)]
    config: PathBuf,
    #[arg(long)]
    state_dir: PathBuf,
    #[arg(long)]
    authorization: Option<PathBuf>,
    #[arg(long)]
    measurements: PathBuf,
    #[arg(long)]
    output: Option<PathBuf>,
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
    /// Export one bounded Hyperagent task pack after exact-channel rights approval
    ExportHyperagentTasks(ExportHyperagentArgs),
    /// Import unchanged original Hyperagent JSONL/manifest artifacts locally
    IngestHyperagent(IngestHyperagentArgs),
    /// Record independently observed usage. Omitting amount records unknown usage, never zero.
    RecordUsage(RecordUsageArgs),
    /// Mark unknown usage reconciled after operator review; no amount is inferred
    ReconcileUsage(ReconcileUsageArgs),
    /// Write machine-readable campaign quality, quota, and ledger telemetry
    Report(ReportArgs),
    /// Plan the owner-operated expanded campaign and evaluate blocking gates offline
    ExpandedPlan(ExpandedPlanArgs),
    /// Write post-campaign expanded measurement, yield, gap, and go/no-go evidence offline
    ExpandedReport(ExpandedReportArgs),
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

fn usage_metadata(common: &UsageCommonArgs) -> UsageMetadata<'_> {
    UsageMetadata {
        batch_id: &common.batch_id,
        currency_unit: &common.currency_unit,
        source: &common.source,
        timestamp: &common.timestamp,
    }
}

fn load_usage_campaign(common: &UsageCommonArgs, operation: &str) -> Result<CampaignState> {
    let (config, campaign, _plan, _taxonomy) =
        load_campaign_context(&common.config, &common.state_dir)?;
    ensure!(
        common.currency_unit == config.budget.currency_unit,
        "{operation} currency unit does not match the owner-configured campaign unit"
    );
    Ok(campaign)
}

fn record_usage_command(args: RecordUsageArgs) -> Result<()> {
    let common = args.common;
    let mut campaign = load_usage_campaign(&common, "usage")?;
    record_usage(
        &mut campaign,
        usage_metadata(&common),
        args.amount_microcredits,
    )?;
    save_campaign(&common.state_dir, &mut campaign)?;
    println!(
        "recorded {} usage for {}",
        if args.amount_microcredits.is_some() {
            "observed"
        } else {
            "unknown"
        },
        common.batch_id
    );
    Ok(())
}

fn reconcile_usage_command(args: ReconcileUsageArgs) -> Result<()> {
    let common = args.common;
    let mut campaign = load_usage_campaign(&common, "reconciliation")?;
    reconcile_usage(&mut campaign, usage_metadata(&common))?;
    save_campaign(&common.state_dir, &mut campaign)?;
    println!(
        "recorded operator usage reconciliation for {}",
        common.batch_id
    );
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
    support::contract_hash(&config, &support::workspace_root()?)?;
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

fn acquire_campaign_lock(command: &Command) -> Result<Option<CampaignLock>> {
    let state_dir = match command {
        Command::Plan(args) => Some(&args.state_dir),
        Command::Procedural(args) => Some(&args.state_dir),
        Command::ExportHyperagentTasks(args) => Some(&args.state_dir),
        Command::IngestHyperagent(args) => Some(&args.state_dir),
        Command::RecordUsage(args) => Some(&args.common.state_dir),
        Command::ReconcileUsage(args) => Some(&args.common.state_dir),
        Command::Report(args) => Some(&args.state_dir),
        Command::ExpandedPlan(args) => Some(&args.state_dir),
        Command::ExpandedReport(args) => Some(&args.state_dir),
        _ => None,
    };
    state_dir.map(|path| lock_campaign(path)).transpose()
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let _campaign_lock = acquire_campaign_lock(&cli.command)?;
    match cli.command {
        Command::Procedural(args) => procedural_ops::procedural_command(args),
        Command::ExportHyperagentTasks(args) => {
            export_hyperagent::export_hyperagent_tasks_command(args)
        }
        Command::IngestHyperagent(args) => ingest_hyperagent::ingest_hyperagent_command(args),
        Command::ExpandedPlan(args) => expanded_ops::expanded_plan_command(args),
        Command::ExpandedReport(args) => expanded_ops::expanded_report_command(args),
        command => dispatch_offline_command(command),
    }
}
