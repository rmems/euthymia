use std::{path::PathBuf, process::ExitCode};

use clap::Parser;
use euthymia_schema::{
    agoge_admission::{SftHandoff, verified_sft_partition_pins},
    benchmark::PinnedFile,
};

#[derive(Parser)]
#[command(about = "Check a pinned Euthymia SFT handoff for Agoge offline")]
struct Args {
    #[arg(long)]
    manifest: PathBuf,
    #[arg(long)]
    manifest_sha256: String,
    #[arg(long)]
    admitted: PathBuf,
    #[arg(long)]
    admission_report: PathBuf,
    #[arg(long)]
    rights_evidence: PathBuf,
    #[arg(long)]
    benchmark_membership: PathBuf,
    #[arg(long)]
    train: PathBuf,
    #[arg(long)]
    validation: PathBuf,
    /// On success, print the verified train and validation JSONL digests as JSON.
    #[arg(long)]
    print_partition_pins: bool,
}

fn main() -> ExitCode {
    let args = Args::parse();
    match verified_sft_partition_pins(SftHandoff {
        manifest: PinnedFile {
            path: &args.manifest,
            sha256: &args.manifest_sha256,
        },
        admitted: &args.admitted,
        admission_report: &args.admission_report,
        rights_evidence: &args.rights_evidence,
        benchmark_membership: &args.benchmark_membership,
        train: &args.train,
        validation: &args.validation,
    }) {
        Ok(pins) => {
            if args.print_partition_pins {
                println!("{}", serde_json::json!(pins));
            } else {
                println!("Pinned Euthymia SFT handoff passed offline preflight.");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}
