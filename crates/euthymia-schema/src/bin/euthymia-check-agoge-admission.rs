use std::{path::PathBuf, process::ExitCode};

use clap::Parser;
use euthymia_schema::{
    agoge_admission::{SftHandoff, verified_training_partition_pins},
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
    /// Independently reviewed, canonical Agoge frozen split manifest for native training.
    #[arg(long, requires = "split_manifest_sha256")]
    split_manifest: Option<PathBuf>,
    #[arg(long, requires = "split_manifest")]
    split_manifest_sha256: Option<String>,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let split = args
        .split_manifest
        .as_deref()
        .zip(args.split_manifest_sha256.as_deref())
        .map(|(path, sha256)| PinnedFile { path, sha256 });
    match verified_training_partition_pins(
        SftHandoff {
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
        },
        split,
    ) {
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
