use std::collections::HashSet;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

use super::input::{FileScorer, InputFileReport, Scorer, sha256_bytes};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    eligible_input_sha256: HashSet<String>,
    historical_scores_sha256: Option<String>,
}

impl Manifest {
    fn verify(&self, inputs: &[InputFileReport]) -> Result<()> {
        ensure!(self.version == 1, "unsupported import manifest version");
        ensure!(
            self.eligible_input_sha256.iter().all(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            }),
            "import manifest must use lowercase SHA-256 hashes"
        );
        for input in inputs {
            ensure!(
                self.eligible_input_sha256.contains(&input.sha256),
                "candidate file is not approved by the import manifest: {}",
                input.path
            );
        }
        Ok(())
    }
}

pub(super) fn verify_import_manifest<'a>(
    path: &Path,
    inputs: &[InputFileReport],
    scorer: &'a dyn Scorer,
) -> Result<(InputFileReport, Option<&'a FileScorer>)> {
    let bytes = fs::read(path)
        .with_context(|| format!("failed to read import manifest {}", path.display()))?;
    let manifest: Manifest =
        serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("invalid import manifest"))?;
    manifest.verify(inputs)?;
    let historical = match manifest.historical_scores_sha256 {
        Some(hash) => Some(
            scorer
                .snapshot()
                .filter(|file| file.source().is_some_and(|source| source.sha256 == hash))
                .context("historical replay requires the approved score file")?,
        ),
        None => None,
    };
    Ok((
        InputFileReport {
            path: path.display().to_string(),
            sha256: sha256_bytes(&bytes),
        },
        historical,
    ))
}
