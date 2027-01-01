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
    Parent(ParentArgs),
}

#[derive(clap::Args)]
struct ParentArgs {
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
}

impl Args {
    fn dpo(&self) -> HandoffInputs<'_> {
        HandoffInputs {
            manifest: PinnedFile {
                path: &self.manifest,
                sha256: &self.manifest_sha256,
            },
            admitted: &self.admitted,
            admission_report: &self.admission_report,
            rights_evidence: &self.rights_evidence,
            benchmark_membership: &self.benchmark_membership,
            train: &self.train,
            validation: &self.validation,
        }
    }
}

impl ParentArgs {
    fn inputs<'a>(&'a self, dpo: HandoffInputs<'a>) -> DpoParentInputs<'a> {
        DpoParentInputs {
            binding: PinnedFile {
                path: &self.binding,
                sha256: &self.binding_sha256,
            },
            sft: HandoffInputs {
                manifest: PinnedFile {
                    path: &self.sft_manifest,
                    sha256: &self.sft_manifest_sha256,
                },
                admitted: &self.sft_admitted,
                admission_report: &self.sft_admission_report,
                rights_evidence: &self.sft_rights_evidence,
                benchmark_membership: dpo.benchmark_membership,
                train: &self.sft_train,
                validation: &self.sft_validation,
            },
            dpo,
            sft_split_manifest: &self.sft_split_manifest,
            adapter_dir: &self.adapter_dir,
        }
    }
}

fn main() -> ExitCode {
    let args = Args::parse();
    let dpo = args.dpo();
    let (result, subject) = match &args.command {
        None => (verify_dpo_handoff(dpo), "DPO handoff"),
        Some(Command::Parent(parent)) => {
            let inputs = parent.inputs(dpo);
            match &parent.base_config {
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
