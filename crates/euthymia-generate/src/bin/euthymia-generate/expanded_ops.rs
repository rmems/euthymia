use super::*;
use euthymia_generate::expanded::{
    OwnerAuthorization, build_expanded_plan, build_expanded_report, read_expanded_campaign_config,
    read_expanded_measurements, read_owner_authorization,
};

fn optional_authorization(path: Option<&Path>) -> Result<Option<OwnerAuthorization>> {
    path.map(read_owner_authorization).transpose()
}

/// Publish a deterministic JSON artifact atomically. Re-running with identical
/// inputs is idempotent; changed inputs fail closed instead of overwriting.
fn publish_deterministic_json(path: &Path, value: &impl Serialize) -> Result<bool> {
    let bytes = serde_json::to_vec_pretty(value)?;
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file() && !metadata.file_type().is_symlink(),
                "existing output {} must be a regular file",
                path.display()
            );
            let existing = fs::read(path)
                .with_context(|| format!("failed to read existing output {}", path.display()))?;
            ensure!(
                existing == bytes,
                "existing output {} differs from deterministic regeneration; refusing overwrite; use a fresh state directory or output path",
                path.display()
            );
            return Ok(false);
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let parent = path
        .parent()
        .context("output path has no parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("failed to create {}", parent.display()))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("output path has no UTF-8 file name")?;
    let temporary = parent.join(format!(".{file_name}.tmp-{}", std::process::id()));
    if let Err(error) = fs::write(&temporary, &bytes) {
        let _ = fs::remove_file(&temporary);
        return Err(error).with_context(|| format!("failed to write {}", temporary.display()));
    }
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error)
            .with_context(|| format!("failed to publish {} atomically", path.display()));
    }
    Ok(true)
}

pub(super) fn expanded_plan_command(args: ExpandedPlanArgs) -> Result<()> {
    let config = read_expanded_campaign_config(&args.config)?;
    let authorization = optional_authorization(args.authorization.as_deref())?;
    let plan = build_expanded_plan(&config, authorization.as_ref())?;
    let path = args.state_dir.join("expanded-plan.json");
    let created = publish_deterministic_json(&path, &plan)?;
    println!(
        "expanded campaign plan {}: initial_target={}, mature_target={}, objectives={}, calibration={} candidates / {} batches, open_gates={}, preparation_complete={}, authorized_for_calibration_slice={}, authorized_for_scaled_batches=false; state={}",
        if created { "written" } else { "unchanged" },
        plan.total_initial_expansion_target,
        plan.total_mature_corpus_target,
        plan.lanes.len(),
        plan.calibration.slice_candidates,
        plan.calibration.slice_batch_count,
        plan.open_gates.len(),
        plan.readiness.preparation_complete,
        plan.readiness.authorized_for_calibration_slice,
        args.state_dir.display()
    );
    if !plan.readiness.preparation_complete {
        eprintln!(
            "expanded campaign is not prepared to issue the calibration slice: {}",
            plan.readiness.blocking_reasons.join(", ")
        );
    }
    Ok(())
}

pub(super) fn expanded_report_command(args: ExpandedReportArgs) -> Result<()> {
    let config = read_expanded_campaign_config(&args.config)?;
    let authorization = optional_authorization(args.authorization.as_deref())?;
    let measurements = read_expanded_measurements(&args.measurements)?;
    let report = build_expanded_report(&config, authorization.as_ref(), &measurements)?;
    let path = args
        .output
        .unwrap_or_else(|| args.state_dir.join("expanded-report.json"));
    let created = publish_deterministic_json(&path, &report)?;
    println!(
        "expanded campaign report {}: planned={}, exported={}, imported={}, schema_valid={}, rejected={}, quarantined={}, duplicates={}, admitted={}, admission_yield={}, scaled_batches_authorized={}, pause_recommended={}; output={}",
        if created { "written" } else { "unchanged" },
        report.totals.planned,
        report.totals.exported,
        report.totals.imported,
        report.totals.schema_valid,
        report.totals.rejected,
        report.totals.quarantined,
        report.totals.duplicates,
        report
            .totals
            .admitted
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_string()),
        report
            .totals
            .admission_yield
            .map(|value| format!("{value:.4}"))
            .unwrap_or_else(|| "unknown".to_string()),
        report.scaled_batches_authorized,
        report.pause.recommended,
        path.display()
    );
    Ok(())
}
