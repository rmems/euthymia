use super::*;

fn validate_ingest_channel(config: &GenerationConfig) -> Result<()> {
    ensure!(
        config.teacher.channel == "hyperagent_web",
        "ingest-web supports only the exact hyperagent_web channel; other teacher channels require separate reviewed infrastructure"
    );
    Ok(())
}

struct IngestFailureContext<'a> {
    state_dir: &'a Path,
    config: &'a GenerationConfig,
    paths: &'a WebIngestPaths,
    batch_id: &'a str,
    taxonomy_sha256: &'a str,
}

fn rejection_kind(detail: &str) -> &'static str {
    if detail.contains("conflict") || detail.contains("duplicate") {
        "ingest_conflict_rejected"
    } else {
        "ingest_rejected"
    }
}

fn audit_rejection_detail(detail: &str, exact_row_count: bool) -> String {
    if exact_row_count {
        return detail.to_string();
    }
    format!(
        "{detail}; affected row count is a minimum artifact-rejection count because the exact rows could not be inspected within the input byte bound"
    )
}

fn record_ingest_failure(
    context: &IngestFailureContext<'_>,
    campaign: &mut CampaignState,
    batch: &mut euthymia_generate::campaign::BatchState,
    error: &anyhow::Error,
) -> Result<()> {
    let detail = error.to_string();
    let kind = rejection_kind(&detail);
    let (affected_rows, exact_row_count) = bounded_rejected_row_count(
        &context.paths.records_jsonl,
        context.config.limits.max_input_bytes,
    );
    batch.rejected_artifact_rows = batch.rejected_artifact_rows.saturating_add(affected_rows);
    if kind == "ingest_conflict_rejected" {
        batch.duplicate_artifact_rows = batch.duplicate_artifact_rows.saturating_add(affected_rows);
    }
    refresh_summary(campaign, batch);
    let audit_detail = audit_rejection_detail(&detail, exact_row_count);
    record_audit_event(
        campaign,
        AuditEventInput {
            kind,
            batch_id: Some(context.batch_id),
            detail: &audit_detail,
            timestamp: &utc_now_timestamp(),
        },
    );
    save_campaign(context.state_dir, campaign)?;
    save_batch(context.state_dir, batch)
}

fn imported_jsonl(
    result: &euthymia_generate::hyperagent_web::WebIngestResult,
    config: &GenerationConfig,
) -> Result<String> {
    let jsonl = serialize_jsonl(&result.records)?;
    ensure!(
        jsonl.len() <= config.limits.max_batch_output_bytes,
        "imported batch exceeds configured output byte bound"
    );
    Ok(jsonl)
}

fn copy_original_artifacts(paths: &WebIngestPaths, output_dir: &Path) -> Result<()> {
    fs::copy(
        &paths.records_jsonl,
        output_dir.join("original-records.jsonl"),
    )?;
    fs::copy(&paths.manifest, output_dir.join("original-manifest.json"))?;
    if let Some(provider) = &paths.provider_evidence {
        fs::copy(provider, output_dir.join("provider-evidence.json"))?;
    }
    Ok(())
}

fn verify_original_artifacts(paths: &WebIngestPaths, output_dir: &Path) -> Result<()> {
    ensure_file_bytes(
        &output_dir.join("original-records.jsonl"),
        &fs::read(&paths.records_jsonl)?,
        "original records artifact",
    )?;
    ensure_file_bytes(
        &output_dir.join("original-manifest.json"),
        &fs::read(&paths.manifest)?,
        "original manifest",
    )?;
    if let Some(provider) = &paths.provider_evidence {
        ensure_file_bytes(
            &output_dir.join("provider-evidence.json"),
            &fs::read(provider)?,
            "provider evidence",
        )?;
    }
    Ok(())
}

struct ImportOutputInput<'a> {
    paths: &'a WebIngestPaths,
    output_root: &'a Path,
    batch_id: &'a str,
    artifact_sha256: &'a str,
    jsonl: &'a str,
    run_bytes: &'a [u8],
}

fn write_import_output(input: ImportOutputInput<'_>) -> Result<PathBuf> {
    write_or_recover_output_batch(
        input.output_root,
        &format!("{}-import-{}", input.batch_id, &input.artifact_sha256[..12]),
        |output_dir| {
            copy_original_artifacts(input.paths, output_dir)?;
            fs::write(output_dir.join("candidates.jsonl"), input.jsonl)?;
            fs::write(output_dir.join("run.json"), input.run_bytes)?;
            Ok(())
        },
        |output_dir| {
            verify_original_artifacts(input.paths, output_dir)?;
            ensure_file_bytes(
                &output_dir.join("candidates.jsonl"),
                input.jsonl.as_bytes(),
                "imported candidates JSONL",
            )?;
            ensure_file_bytes(
                &output_dir.join("run.json"),
                input.run_bytes,
                "ingest run report",
            )
        },
    )
}

fn report_hash<'a>(
    result: &'a euthymia_generate::hyperagent_web::WebIngestResult,
    field: &str,
) -> Result<&'a str> {
    result.report[field]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("ingest report {field} missing"))
}

fn import_evidence(
    result: &euthymia_generate::hyperagent_web::WebIngestResult,
    artifact_sha256: &str,
) -> Result<ImportEvidence> {
    Ok(ImportEvidence {
        artifact_sha256: artifact_sha256.to_string(),
        manifest_sha256: report_hash(result, "manifest_sha256")?.to_string(),
        provider_sha256: result.report["provider_evidence_sha256"]
            .as_str()
            .map(str::to_string),
        rights_sha256: report_hash(result, "rights_registry_sha256")?.to_string(),
        quarantined: result.quarantined,
        training_or_export_approved: result.rights_training_or_export_approved,
    })
}

struct ImportCommit<'a> {
    state_dir: &'a Path,
    result: &'a euthymia_generate::hyperagent_web::WebIngestResult,
    evidence: ImportEvidence,
    artifact_sha256: &'a str,
    batch_id: &'a str,
}

fn commit_imported_batch(
    campaign: &mut CampaignState,
    batch: &mut euthymia_generate::campaign::BatchState,
    commit: ImportCommit<'_>,
) -> Result<()> {
    mark_batch_imported(batch, &commit.result.records, campaign, commit.evidence)?;
    for record in &commit.result.records {
        campaign.normalized_content_index.insert(
            normalized_text_hash(&record.user_message, &record.response),
            record.scenario_id.clone(),
        );
    }
    campaign.artifact_index.insert(
        commit.artifact_sha256.to_string(),
        commit.batch_id.to_string(),
    );
    refresh_summary(campaign, batch);
    save_campaign(commit.state_dir, campaign)?;
    save_batch(commit.state_dir, batch)
}

fn load_ingest_batch(
    args: &IngestWebArgs,
) -> Result<(
    GenerationConfig,
    CampaignState,
    Taxonomy,
    euthymia_generate::campaign::BatchState,
)> {
    let (config, campaign, plan, taxonomy) = load_campaign_context(&args.config, &args.state_dir)?;
    validate_ingest_channel(&config)?;
    validate_batch_name(&args.batch_id)?;
    let batch = materialize_batch(&args.state_dir, &campaign, &plan, &args.batch_id)?;
    Ok((config, campaign, taxonomy, batch))
}

fn ingest_or_record_failure(
    context: &IngestFailureContext<'_>,
    campaign: &mut CampaignState,
    batch: &mut euthymia_generate::campaign::BatchState,
) -> Result<euthymia_generate::hyperagent_web::WebIngestResult> {
    let input = euthymia_generate::hyperagent_web::WebIngestInput {
        paths: context.paths,
        config: context.config,
        campaign,
        batch,
        taxonomy_sha256: context.taxonomy_sha256,
    };
    match ingest(input) {
        Ok(result) => Ok(result),
        Err(error) => {
            record_ingest_failure(context, campaign, batch, &error)?;
            Err(error)
        }
    }
}

struct WrittenImport {
    artifact_sha256: String,
    output_dir: PathBuf,
    evidence: ImportEvidence,
}

struct ImportedOutputContext<'a> {
    result: &'a euthymia_generate::hyperagent_web::WebIngestResult,
    config: &'a GenerationConfig,
    paths: &'a WebIngestPaths,
    output_root: &'a Path,
    batch_id: &'a str,
}

fn write_imported_output(context: ImportedOutputContext<'_>) -> Result<WrittenImport> {
    let jsonl = imported_jsonl(context.result, context.config)?;
    let artifact_sha256 = report_hash(context.result, "records_artifact_sha256")?.to_string();
    let ingest_run_bytes = serde_json::to_vec_pretty(&context.result.report)?;
    let output_dir = write_import_output(ImportOutputInput {
        paths: context.paths,
        output_root: context.output_root,
        batch_id: context.batch_id,
        artifact_sha256: &artifact_sha256,
        jsonl: &jsonl,
        run_bytes: &ingest_run_bytes,
    })?;
    let evidence = import_evidence(context.result, &artifact_sha256)?;
    Ok(WrittenImport {
        artifact_sha256,
        output_dir,
        evidence,
    })
}

pub(super) fn ingest_web_command(args: IngestWebArgs) -> Result<()> {
    let paths = args.paths();
    let (config, mut campaign, taxonomy, mut batch) = load_ingest_batch(&args)?;
    let state_dir = args.state_dir;
    let output_root = args.output_root;
    let batch_id = args.batch_id;
    let result = ingest_or_record_failure(
        &IngestFailureContext {
            state_dir: &state_dir,
            config: &config,
            paths: &paths,
            batch_id: &batch_id,
            taxonomy_sha256: &taxonomy.taxonomy_sha256,
        },
        &mut campaign,
        &mut batch,
    )?;
    if result.idempotent_reimport {
        println!("artifact already imported for {batch_id}; idempotent re-import made no changes");
        return Ok(());
    }
    let written = write_imported_output(ImportedOutputContext {
        result: &result,
        config: &config,
        paths: &paths,
        output_root: &output_root,
        batch_id: &batch_id,
    })?;
    commit_imported_batch(
        &mut campaign,
        &mut batch,
        ImportCommit {
            state_dir: &state_dir,
            result: &result,
            evidence: written.evidence,
            artifact_sha256: &written.artifact_sha256,
            batch_id: &batch_id,
        },
    )?;
    println!(
        "imported {} web candidates for {}; quarantined={}; output={}",
        result.records.len(),
        batch_id,
        result.quarantined,
        written.output_dir.display()
    );
    Ok(())
}
