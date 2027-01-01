use super::*;

struct ProceduralArtifacts {
    jsonl: String,
    coverage_bytes: Vec<u8>,
    diversity_bytes: Vec<u8>,
    run_bytes: Vec<u8>,
}

struct ProceduralRunFacts<'a> {
    campaign_id: &'a str,
    batch_id: &'a str,
    run_id: &'a str,
    slots: &'a [euthymia_generate::plan::SlotBlueprint],
    hashes: &'a InputHashes,
    taxonomy_sha256: &'a str,
    row_count: usize,
}

fn validate_procedural_novelty(
    records: &[euthymia_schema::records::SftRecordV2],
    campaign: &CampaignState,
    batch_id: &str,
) -> Result<()> {
    let mut batch_content_hashes = std::collections::HashSet::new();
    for record in records {
        let normalized = normalized_text_hash(&record.user_message, &record.response);
        ensure!(
            batch_content_hashes.insert(normalized.clone()),
            "duplicate normalized exact content within batch {}",
            batch_id
        );
        euthymia_generate::campaign::register_content_hash(
            campaign,
            &normalized,
            &record.scenario_id,
        )?;
    }
    Ok(())
}

fn procedural_artifacts(
    records: &[euthymia_schema::records::SftRecordV2],
    config: &GenerationConfig,
    taxonomy: &Taxonomy,
    facts: ProceduralRunFacts<'_>,
) -> Result<ProceduralArtifacts> {
    let jsonl = serialize_jsonl(records)?;
    ensure!(
        jsonl.len() <= config.limits.max_batch_output_bytes,
        "procedural batch exceeds configured output byte bound"
    );
    let coverage_bytes = serde_json::to_vec_pretty(&coverage_report(records, taxonomy))?;
    let diversity_report_bytes = match config.template_version()? {
        TemplateVersion::V1 => diversity_report(records, facts.slots, config.seed),
        TemplateVersion::V2 => template_v2::diversity_report(records, facts.slots, config.seed),
    };
    let diversity_bytes = serde_json::to_vec_pretty(&diversity_report_bytes)?;
    let run_bytes = serde_json::to_vec_pretty(&json!({
        "schema":"euthymia-generation-run-v1",
        "campaign_id":facts.campaign_id,
        "batch_id":facts.batch_id,
        "run_id":facts.run_id,
        "config_sha256":facts.hashes.config_sha256,
        "template_sha256":facts.hashes.template_sha256,
        "taxonomy_sha256":facts.taxonomy_sha256,
        "contract_sha256":facts.hashes.contract_sha256,
        "candidates_sha256":sha256_hex(jsonl.as_bytes()),
        "row_count":facts.row_count,
        "review_status":"pending",
        "training_eligible":false,
        "export_eligible":false,
        "contract_sections_evaluated":["§3 Critical Failures @ V0.1.0","§4 Privacy Rule @ V0.1.0"],
        "note":"raw candidate batch only; independent admission is required before any training use"
    }))?;
    Ok(ProceduralArtifacts {
        jsonl,
        coverage_bytes,
        diversity_bytes,
        run_bytes,
    })
}

fn write_procedural_artifacts(
    output_root: &Path,
    batch_id: &str,
    artifacts: &ProceduralArtifacts,
) -> Result<PathBuf> {
    write_or_recover_output_batch(
        output_root,
        &format!("{batch_id}-procedural"),
        |output_dir| {
            fs::write(output_dir.join("candidates.jsonl"), &artifacts.jsonl)?;
            fs::write(
                output_dir.join("coverage-report.json"),
                &artifacts.coverage_bytes,
            )?;
            fs::write(
                output_dir.join("diversity-report.json"),
                &artifacts.diversity_bytes,
            )?;
            fs::write(output_dir.join("run.json"), &artifacts.run_bytes)?;
            Ok(())
        },
        |output_dir| {
            ensure_file_bytes(
                &output_dir.join("candidates.jsonl"),
                artifacts.jsonl.as_bytes(),
                "candidates JSONL",
            )?;
            ensure_file_bytes(
                &output_dir.join("coverage-report.json"),
                &artifacts.coverage_bytes,
                "coverage report",
            )?;
            ensure_file_bytes(
                &output_dir.join("diversity-report.json"),
                &artifacts.diversity_bytes,
                "diversity report",
            )?;
            ensure_file_bytes(
                &output_dir.join("run.json"),
                &artifacts.run_bytes,
                "run report",
            )
        },
    )
}

fn commit_procedural_batch(
    state_dir: &Path,
    campaign: &mut CampaignState,
    batch: &mut euthymia_generate::campaign::BatchState,
    records: &[euthymia_schema::records::SftRecordV2],
) -> Result<()> {
    mark_batch_written(batch, records, campaign)?;
    for record in records {
        campaign.normalized_content_index.insert(
            normalized_text_hash(&record.user_message, &record.response),
            record.scenario_id.clone(),
        );
    }
    save_batch_progress(state_dir, campaign, batch)
}

struct PreparedProcedural {
    campaign: CampaignState,
    batch: euthymia_generate::campaign::BatchState,
    batch_id: String,
    records: Vec<euthymia_schema::records::SftRecordV2>,
    artifacts: ProceduralArtifacts,
}

fn procedural_input_context(
    args: &ProceduralArgs,
) -> Result<(
    GenerationConfig,
    CampaignState,
    euthymia_generate::plan::CampaignPlan,
    Taxonomy,
    InputHashes,
)> {
    let (config, campaign, plan, taxonomy) = load_campaign_context(&args.config, &args.state_dir)?;
    let root = workspace_root()?;
    let (hashes, _) = input_hashes(&config, &root)?;
    Ok((config, campaign, plan, taxonomy, hashes))
}

fn select_procedural_batch(
    state_dir: &Path,
    campaign: &CampaignState,
    plan: &euthymia_generate::plan::CampaignPlan,
    requested: Option<String>,
) -> Result<(String, euthymia_generate::campaign::BatchState)> {
    let batch_id = select_batch(campaign, requested, "procedural")?;
    let batch = materialize_batch(state_dir, campaign, plan, &batch_id)?;
    ensure!(
        batch
            .tasks
            .iter()
            .all(|task| task.procedural_status == LaneStatus::Planned),
        "batch {batch_id} procedural output is already committed; refusing rewrite"
    );
    Ok((batch_id, batch))
}

struct ValidRecordInput<'a> {
    config: &'a GenerationConfig,
    campaign: &'a CampaignState,
    plan: &'a euthymia_generate::plan::CampaignPlan,
    taxonomy: &'a Taxonomy,
    batch: &'a euthymia_generate::campaign::BatchState,
    batch_id: &'a str,
    hashes: &'a InputHashes,
}

fn generate_valid_records(
    input: ValidRecordInput<'_>,
) -> Result<Vec<euthymia_schema::records::SftRecordV2>> {
    let slots = input
        .plan
        .slots(input.batch.slot_start, input.batch.slot_end)?;
    let run_id = run_id(input.config, input.hashes);
    let records = generate_batch_records(&slots, input.config, input.taxonomy, &run_id)?;
    validate_records(&records)?;
    validate_procedural_novelty(&records, input.campaign, input.batch_id)?;
    Ok(records)
}

fn prepare_procedural(args: &ProceduralArgs) -> Result<PreparedProcedural> {
    let (config, campaign, plan, taxonomy, hashes) = procedural_input_context(args)?;
    let (batch_id, batch) =
        select_procedural_batch(&args.state_dir, &campaign, &plan, args.batch_id.clone())?;
    let records = generate_valid_records(ValidRecordInput {
        config: &config,
        campaign: &campaign,
        plan: &plan,
        taxonomy: &taxonomy,
        batch: &batch,
        batch_id: &batch_id,
        hashes: &hashes,
    })?;
    let slots = plan.slots(batch.slot_start, batch.slot_end)?;
    let run_id = run_id(&config, &hashes);
    let artifacts = procedural_artifacts(
        &records,
        &config,
        &taxonomy,
        ProceduralRunFacts {
            campaign_id: &campaign.campaign_id,
            batch_id: &batch_id,
            run_id: &run_id,
            slots: &slots,
            hashes: &hashes,
            taxonomy_sha256: &taxonomy.taxonomy_sha256,
            row_count: records.len(),
        },
    )?;
    Ok(PreparedProcedural {
        campaign,
        batch,
        batch_id,
        records,
        artifacts,
    })
}

pub(super) fn procedural_command(args: ProceduralArgs) -> Result<()> {
    let state_dir = args.state_dir.clone();
    let output_root = args.output_root.clone();
    let mut prepared = prepare_procedural(&args)?;
    let output_dir =
        write_procedural_artifacts(&output_root, &prepared.batch_id, &prepared.artifacts)?;
    commit_procedural_batch(
        &state_dir,
        &mut prepared.campaign,
        &mut prepared.batch,
        &prepared.records,
    )?;
    println!(
        "wrote {} procedural candidates for {}; sha256={}; output={}",
        prepared.records.len(),
        prepared.batch_id,
        sha256_hex(prepared.artifacts.jsonl.as_bytes()),
        output_dir.display()
    );
    Ok(())
}
