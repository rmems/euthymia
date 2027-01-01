//! Offline CLI for the Euthymia CPT psychology corpus.
//!
//! Subcommands:
//!   validate        validate a manifest and print a reproducible report
//!   handoff         emit an immutable CPT handoff into a fresh directory
//!   verify-handoff  verify digests, boundaries, and deterministic replay

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use euthymia_corpus::{emit_handoff, validate_manifest, validation_report_bytes, verify_handoff};

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Validate a manifest and emit a reproducible validation report
    Validate {
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        report: Option<PathBuf>,
    },
    /// Emit an immutable CPT document handoff in a fresh directory
    Handoff {
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        release: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Verify handoff digests, boundaries, and deterministic replay
    VerifyHandoff {
        #[arg(long)]
        handoff: PathBuf,
        #[arg(long)]
        manifest: PathBuf,
    },
}

fn run() -> Result<()> {
    match Cli::parse().command {
        Command::Validate { manifest, report } => {
            let outcome = validate_manifest(&manifest)?;
            let bytes = validation_report_bytes(&outcome.report)?;
            if let Some(path) = report {
                if let Some(parent) = path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&path, &bytes)
                    .with_context(|| format!("failed to write report {}", path.display()))?;
            }
            print!("{}", String::from_utf8(bytes)?);
            if !outcome.report.valid {
                eprintln!("manifest invalid: {} error(s)", outcome.report.errors.len());
                std::process::exit(1);
            }
            Ok(())
        }
        Command::Handoff {
            manifest,
            release,
            out,
        } => {
            let handoff = emit_handoff(&manifest, &release, &out)?;
            println!("{}", serde_json::to_string_pretty(&handoff)?);
            eprintln!(
                "emitted immutable CPT handoff to {} (documents={}, loss_bearing_tokens={})",
                out.display(),
                handoff.total_documents,
                handoff.total_loss_bearing_tokens
            );
            Ok(())
        }
        Command::VerifyHandoff { handoff, manifest } => {
            let verification = verify_handoff(&handoff, &manifest)?;
            println!("{}", serde_json::to_string_pretty(&verification)?);
            if !verification.valid {
                eprintln!(
                    "handoff verification failed: {} error(s)",
                    verification.errors.len()
                );
                std::process::exit(1);
            }
            Ok(())
        }
    }
}

fn main() -> Result<()> {
    if let Err(error) = run() {
        bail!("{error:#}");
    }
    Ok(())
}
