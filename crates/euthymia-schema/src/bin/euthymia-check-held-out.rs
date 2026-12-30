use std::{path::PathBuf, process::ExitCode};

use clap::Parser;
use euthymia_schema::benchmark::{PinnedFile, verify_disjoint};

#[derive(Parser)]
#[command(about = "Check pinned Euthymia train and validation rows against #19 membership offline")]
struct Args {
    #[arg(long)]
    benchmark_membership: PathBuf,
    #[arg(long)]
    benchmark_membership_sha256: String,
    #[arg(long)]
    benchmark_sha256: String,
    #[arg(long)]
    train: PathBuf,
    #[arg(long)]
    train_sha256: String,
    #[arg(long)]
    validation: PathBuf,
    #[arg(long)]
    validation_sha256: String,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let result = verify_disjoint(
        PinnedFile {
            path: &args.benchmark_membership,
            sha256: &args.benchmark_membership_sha256,
        },
        &args.benchmark_sha256,
        PinnedFile {
            path: &args.train,
            sha256: &args.train_sha256,
        },
        PinnedFile {
            path: &args.validation,
            sha256: &args.validation_sha256,
        },
    );
    match result {
        Ok(()) => {
            println!(
                "Pinned train and validation membership is disjoint from the pinned benchmark membership."
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}
