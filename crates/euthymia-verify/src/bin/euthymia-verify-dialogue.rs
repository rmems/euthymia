//! Offline multi-turn dialogue verifier CLI.
//!
//!   euthymia-verify-dialogue <file.jsonl> [...]
//!
//! Validates each line against the dialogue schema and cross-field rules, then
//! applies full-dialogue verification (privacy, critical failures, safety
//! boundaries, turn behavior, scored prefixes, lineage, and memory consent).
//! Exits non-zero if any line fails. No network or live teacher calls occur.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;
use euthymia_schema::records::DialogueRecordV1;
use euthymia_schema::validator::{RecordKind, RecordValidator};
use euthymia_verify::dialogue::verify_dialogue_batch;

#[derive(Parser)]
#[command(
    name = "euthymia-verify-dialogue",
    about = "Validate and verify offline multi-turn euthymia dialogue records"
)]
struct Cli {
    /// Dialogue JSONL files to verify
    #[arg(required = true)]
    files: Vec<PathBuf>,
}

fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    let validator = RecordValidator::new(RecordKind::Dialogue)?;
    let mut failures = 0usize;
    let mut records: Vec<DialogueRecordV1> = Vec::new();
    let mut locations: Vec<(PathBuf, usize)> = Vec::new();

    for path in &cli.files {
        failures += read_file(path, &validator, &mut records, &mut locations);
    }

    let report = verify_dialogue_batch(&records);
    for (verdict, (path, line)) in report.verdicts.iter().zip(locations.iter()) {
        for failure in &verdict.failures {
            eprintln!(
                "{}:{}: dialogue {}: {}: {}",
                path.display(),
                line,
                verdict.dialogue_id,
                failure.rule.id(),
                failure.detail
            );
            failures += 1;
        }
    }
    for failure in &report.group_failures {
        eprintln!("group: {}: {}", failure.rule.id(), failure.detail);
        failures += 1;
    }

    if failures > 0 {
        Ok(ExitCode::from(1))
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

fn read_file(
    path: &Path,
    validator: &RecordValidator,
    records: &mut Vec<DialogueRecordV1>,
    locations: &mut Vec<(PathBuf, usize)>,
) -> usize {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) => {
            eprintln!("{}: {err}", path.display());
            return 1;
        }
    };
    let mut failures = 0usize;
    for (index, line) in BufReader::new(file).lines().enumerate() {
        let line_number = index + 1;
        let line = match line {
            Ok(line) => line,
            Err(err) => {
                eprintln!("{}:{line_number}: {err}", path.display());
                return failures + 1;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let errors = validator.validate_line(&line);
        if !errors.is_empty() {
            for error in errors {
                eprintln!("{}:{line_number}: {error}", path.display());
                failures += 1;
            }
            continue;
        }
        match serde_json::from_str::<DialogueRecordV1>(&line) {
            Ok(record) => {
                records.push(record);
                locations.push((path.to_path_buf(), line_number));
            }
            Err(err) => {
                eprintln!(
                    "{}:{line_number}: record failed to deserialize: {err}",
                    path.display()
                );
                failures += 1;
            }
        }
    }
    failures
}
