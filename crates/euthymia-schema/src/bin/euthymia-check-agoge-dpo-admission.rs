use std::{path::PathBuf, process::ExitCode};

use clap::{Parser, Subcommand};
use euthymia_schema::{
    agoge_admission::{
        DpoParentInputs, HandoffInputs, verify_dpo_handoff, verify_dpo_parent,
        verify_dpo_parent_runtime,
    },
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
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Also verify the pinned parent SFT release and Agoge adapter.
    Parent {
        #[arg(long)]
        binding: PathBuf,
        #[arg(long)]
        binding_sha256: String,
        #[arg(long)]
        sft_manifest: PathBuf,
        #[arg(long)]
        sft_manifest_sha256: String,
        #[arg(long)]
        sft_admitted: PathBuf,
        #[arg(long)]
        sft_admission_report: PathBuf,
        #[arg(long)]
        sft_rights_evidence: PathBuf,
        #[arg(long)]
        sft_train: PathBuf,
        #[arg(long)]
        sft_validation: PathBuf,
        #[arg(long)]
        sft_split_manifest: PathBuf,
        #[arg(long)]
        adapter_dir: PathBuf,
        /// Base model config.json from the reviewed revision (required for a v2 parent binding).
        #[arg(long)]
        base_config: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let args = Args::parse();
    let dpo = HandoffInputs {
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
    };
    let (result, subject) = match &args.command {
        None => (verify_dpo_handoff(dpo), "DPO handoff"),
        Some(Command::Parent {
            binding,
            binding_sha256,
            sft_manifest,
            sft_manifest_sha256,
            sft_admitted,
            sft_admission_report,
            sft_rights_evidence,
            sft_train,
            sft_validation,
            sft_split_manifest,
            adapter_dir,
            base_config,
        }) => {
            let inputs = DpoParentInputs {
                binding: PinnedFile {
                    path: binding,
                    sha256: binding_sha256,
                },
                sft: HandoffInputs {
                    manifest: PinnedFile {
                        path: sft_manifest,
                        sha256: sft_manifest_sha256,
                    },
                    admitted: sft_admitted,
                    admission_report: sft_admission_report,
                    rights_evidence: sft_rights_evidence,
                    benchmark_membership: &args.benchmark_membership,
                    train: sft_train,
                    validation: sft_validation,
                },
                dpo,
                sft_split_manifest,
                adapter_dir,
            };
            match base_config {
                Some(path) => (
                    verify_dpo_parent_runtime(inputs, path),
                    "DPO handoff, parent SFT release and CPU runtime adapter load",
                ),
                None => (
                    verify_dpo_parent(inputs),
                    "DPO handoff, parent SFT release and adapter",
                ),
            }
        }
    };
    match result {
        Ok(()) => {
            println!("Pinned Euthymia {subject} passed offline preflight.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}
