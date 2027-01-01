use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};
use euthymia_diversity::{AuditPolicy, CalibrationFixture, DiversityDoc, audit, run_calibration};
use serde_json::Value;

#[derive(Parser)]
#[command(
    name = "euthymia-diversity",
    about = "Offline scenario-lineage and semantic-diversity verification; reports only, never deletes"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct AuditArgs {
    /// Corpus file: JSON array of documents or JSONL with one document per line
    #[arg(long)]
    input: PathBuf,
    /// Optional audit policy JSON
    #[arg(long)]
    policy: Option<PathBuf>,
    /// Write the JSON report here instead of stdout
    #[arg(long)]
    output: Option<PathBuf>,
}

#[derive(Args)]
struct CalibrateArgs {
    /// Calibration fixture JSON
    #[arg(long)]
    fixture: PathBuf,
    /// Write the JSON report here instead of stdout
    #[arg(long)]
    output: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Audit a corpus and emit a deterministic diversity, contamination, and lineage report
    Audit(AuditArgs),
    /// Run calibration fixtures and report false positives, missed overlaps, and quarantine mismatches
    Calibrate(CalibrateArgs),
}

fn load_docs(path: &Path) -> Result<Vec<DiversityDoc>> {
    let bytes =
        fs::read_to_string(path).with_context(|| format!("failed to read {}", path.display()))?;
    if path
        .extension()
        .is_some_and(|extension| extension == "jsonl")
    {
        let mut docs = Vec::new();
        for (index, line) in bytes.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            docs.push(
                serde_json::from_str(line).with_context(|| {
                    format!("{}:{} invalid document", path.display(), index + 1)
                })?,
            );
        }
        Ok(docs)
    } else {
        serde_json::from_str(&bytes)
            .with_context(|| format!("{} invalid document array", path.display()))
    }
}

fn write_report(value: &Value, output: Option<&Path>) -> Result<()> {
    let serialized = serde_json::to_string_pretty(value)?;
    if let Some(path) = output {
        fs::write(path, format!("{serialized}\n"))
            .with_context(|| format!("failed to write {}", path.display()))?;
        println!("wrote {}", path.display());
    } else {
        println!("{serialized}");
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Audit(args) => {
            let docs = load_docs(&args.input)?;
            let policy = match &args.policy {
                Some(path) => {
                    let bytes = fs::read_to_string(path)
                        .with_context(|| format!("failed to read {}", path.display()))?;
                    serde_json::from_str::<AuditPolicy>(&bytes)
                        .with_context(|| format!("{} invalid audit policy", path.display()))?
                }
                None => AuditPolicy::default(),
            };
            let report = audit(&docs, &policy)?;
            write_report(&serde_json::to_value(&report)?, args.output.as_deref())?;
        }
        Command::Calibrate(args) => {
            let bytes = fs::read_to_string(&args.fixture)
                .with_context(|| format!("failed to read {}", args.fixture.display()))?;
            let fixture: CalibrationFixture = serde_json::from_str(&bytes).with_context(|| {
                format!("{} invalid calibration fixture", args.fixture.display())
            })?;
            let report = run_calibration(&fixture)?;
            write_report(&serde_json::to_value(&report)?, args.output.as_deref())?;
        }
    }
    Ok(())
}
