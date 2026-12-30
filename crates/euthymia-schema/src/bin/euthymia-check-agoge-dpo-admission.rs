use std::{path::PathBuf, process::ExitCode};

use clap::Parser;
use euthymia_schema::{
    agoge_admission::{HandoffInputs, verify_dpo_handoff},
    benchmark::PinnedFile,
};

#[derive(Parser)]
#[command(about = "Check a pinned, pair-preserving Euthymia DPO handoff offline")]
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
}

fn main() -> ExitCode {
    let args = Args::parse();
    match verify_dpo_handoff(HandoffInputs {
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
        Ok(()) => {
            println!("Pinned Euthymia DPO handoff passed offline preflight.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}
