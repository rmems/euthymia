//! euthymia-admit — verification and admission CLI for SFT JSONL batches.
//!
//!   euthymia-admit --scores scores.jsonl --import-manifest manifest.json --batch NAME INPUT.jsonl [...]
//!
//! Rows are never mutated in place. Admitted output lands under
//! `data/admitted/`, rejected output under `data/rejected/`, and the
//! machine-readable report records every row decision and input hash.

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use euthymia_verify::{AdmissionConfig, FileScorer, admit_batch, require_exists};

#[derive(Parser)]
#[command(
    name = "euthymia-admit",
    about = "Admit or reject euthymia SFT records through schema, privacy, critical-failure, and rubric gates"
)]
struct Cli {
    /// JSONL score file keyed by scenario_id
    #[arg(long)]
    scores: PathBuf,
    /// Trusted manifest approving the exact candidate-file hashes
    #[arg(long)]
    import_manifest: PathBuf,
    /// Batch name used for admitted/rejected output filenames
    #[arg(long)]
    batch: String,
    /// Output root containing admitted/ and rejected/ (default: data)
    #[arg(long, default_value = "data")]
    output_root: PathBuf,
    /// Unused admission report path (default: `OUTPUT_ROOT/admission_report.json`)
    #[arg(long)]
    report: Option<PathBuf>,
    /// Input candidate JSONL files; input verification fields are ignored
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    require_exists(&cli.scores, "score file")?;
    for input in &cli.inputs {
        require_exists(input, "input file")?;
    }

    let scorer = FileScorer::load(&cli.scores)?;
    let report = cli
        .report
        .unwrap_or_else(|| cli.output_root.join("admission_report.json"));
    let config = AdmissionConfig {
        batch: &cli.batch,
        output_root: &cli.output_root,
        report_path: &report,
        import_manifest: Some(&cli.import_manifest),
    };
    let outputs = admit_batch(&cli.inputs, &scorer, &config)?;

    println!("admitted: {}", outputs.admitted.display());
    println!("rejected: {}", outputs.rejected.display());
    println!("report: {}", outputs.report.display());
    Ok(())
}
