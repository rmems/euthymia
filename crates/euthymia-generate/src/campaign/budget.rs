use std::collections::BTreeMap;

use anyhow::{Result, bail, ensure};

use crate::{GenerationConfig, utc_now_timestamp, valid_timestamp};

use super::state::{AuditEvent, BatchState, CampaignState, LedgerEntry};

fn batch_liability_microcredits(campaign: &CampaignState) -> BTreeMap<String, (u128, u128)> {
    let mut totals: BTreeMap<String, (u128, u128)> = BTreeMap::new();
    for entry in &campaign.ledger {
        let Some(batch_id) = &entry.batch_id else {
            continue;
        };
        let totals_entry = totals.entry(batch_id.clone()).or_insert((0, 0));
        match (entry.kind.as_str(), entry.amount_microcredits) {
            ("reserve", Some(amount)) => totals_entry.0 += u128::from(amount),
            ("usage_observed", Some(amount)) => {
                totals_entry.1 += u128::from(amount);
            }
            _ => {}
        }
    }
    totals
}

pub(crate) fn campaign_liability_microcredits(campaign: &CampaignState) -> u128 {
    batch_liability_microcredits(campaign)
        .values()
        .map(|(reserved, observed)| (*reserved).max(*observed))
        .sum()
}

pub(crate) fn unreconciled_unknown_usage(campaign: &CampaignState) -> bool {
    campaign.ledger.iter().any(|entry| {
        entry.kind == "usage_unknown"
            && !campaign.ledger.iter().any(|later| {
                later.kind == "reconciliation"
                    && later.sequence > entry.sequence
                    && later.batch_id == entry.batch_id
            })
    })
}

fn existing_batch_reserve(campaign: &CampaignState, batch_id: &str) -> Result<Option<u64>> {
    let existing_reserves: Vec<u64> = campaign
        .ledger
        .iter()
        .filter(|entry| entry.kind == "reserve" && entry.batch_id.as_deref() == Some(batch_id))
        .filter_map(|entry| entry.amount_microcredits)
        .collect();
    match existing_reserves.as_slice() {
        [] => Ok(None),
        [existing] => Ok(Some(*existing)),
        _ => bail!(
            "existing budget reserve for batch {batch_id} is missing, duplicated, or inconsistent"
        ),
    }
}

fn validate_budget_ceiling(config: &GenerationConfig, liability: u128, amount: u64) -> Result<()> {
    if let Some(ceiling) = config.budget.batch_ceiling_microcredits {
        ensure!(
            amount <= ceiling,
            "batch budget ceiling exceeded: reserve {amount} > ceiling {ceiling} microcredits"
        );
    }
    if let Some(ceiling) = config.budget.campaign_ceiling_microcredits {
        ensure!(
            liability + u128::from(amount) <= u128::from(ceiling),
            "campaign budget ceiling would be exceeded; task-pack issuance stops"
        );
    }
    Ok(())
}

struct ReserveRecord<'a> {
    batch_id: &'a str,
    amount: u64,
    note: &'a str,
}

fn push_reserve(
    campaign: &mut CampaignState,
    config: &GenerationConfig,
    reserve: ReserveRecord<'_>,
) {
    campaign.ledger.push(LedgerEntry {
        sequence: campaign.ledger.len() as u64 + 1,
        kind: "reserve".to_string(),
        batch_id: Some(reserve.batch_id.to_string()),
        amount_microcredits: Some(reserve.amount),
        currency_unit: config.budget.currency_unit.clone(),
        source: "owner_configured_estimate".to_string(),
        timestamp: utc_now_timestamp(),
        note: Some(reserve.note.to_string()),
    });
}

pub fn reserve_export_budget(
    campaign: &mut CampaignState,
    config: &GenerationConfig,
    batch_id: &str,
    task_count: usize,
) -> Result<u64> {
    ensure!(
        !unreconciled_unknown_usage(campaign),
        "usage is unknown; reconcile consumption before issuing more task packs"
    );
    let per_task = config
        .budget
        .reserve_per_task_microcredits
        .or(config.budget.estimated_cost_per_task_microcredits)
        .unwrap_or(0);
    let amount = per_task
        .checked_mul(task_count as u64)
        .ok_or_else(|| anyhow::anyhow!("budget reserve overflows u64"))?;
    if let Some(existing) = existing_batch_reserve(campaign, batch_id)? {
        ensure!(
            existing == amount,
            "existing budget reserve for batch {batch_id} is missing, duplicated, or inconsistent"
        );
        return Ok(amount);
    }
    validate_budget_ceiling(config, campaign_liability_microcredits(campaign), amount)?;
    push_reserve(
        campaign,
        config,
        ReserveRecord {
            batch_id,
            amount,
            note: "local issuance reserve; direct Hyperagent execution cannot enforce remote provider spend",
        },
    );
    Ok(amount)
}

pub(crate) fn ensure_reconciled_export_reserve(
    campaign: &mut CampaignState,
    config: &GenerationConfig,
    batch: &BatchState,
) -> Result<()> {
    let Some(amount) = batch.export_reserve_microcredits else {
        return Ok(());
    };
    ensure!(
        batch.exported_artifact_sha256.is_some(),
        "batch {} records an export reserve without an exported artifact",
        batch.batch_id
    );
    if let Some(existing) = existing_batch_reserve(campaign, &batch.batch_id)? {
        ensure!(
            existing == amount,
            "existing budget reserve for batch {} is missing, duplicated, or inconsistent",
            batch.batch_id
        );
        return Ok(());
    }
    push_reserve(
        campaign,
        config,
        ReserveRecord {
            batch_id: &batch.batch_id,
            amount,
            note: "recovered issuance reserve from exported batch checkpoint after interrupted commit",
        },
    );
    Ok(())
}

pub struct AuditEventInput<'a> {
    pub kind: &'a str,
    pub batch_id: Option<&'a str>,
    pub detail: &'a str,
    pub timestamp: &'a str,
}

pub fn record_audit_event(campaign: &mut CampaignState, input: AuditEventInput<'_>) {
    campaign.audit_events.push(AuditEvent {
        sequence: campaign.audit_events.len() as u64 + 1,
        kind: input.kind.to_string(),
        batch_id: input.batch_id.map(str::to_string),
        detail: input.detail.to_string(),
        timestamp: input.timestamp.to_string(),
    });
}

pub struct RetryRefusalInput<'a> {
    pub batch_id: &'a str,
    pub operation: &'a str,
    pub currency_unit: &'a str,
    pub timestamp: &'a str,
}

pub fn record_retry_refusal(campaign: &mut CampaignState, input: RetryRefusalInput<'_>) {
    campaign.ledger.push(LedgerEntry {
        sequence: campaign.ledger.len() as u64 + 1,
        kind: "retry_refused".to_string(),
        batch_id: Some(input.batch_id.to_string()),
        amount_microcredits: None,
        currency_unit: input.currency_unit.to_string(),
        source: "operator_retry_attempt".to_string(),
        timestamp: input.timestamp.to_string(),
        note: Some(format!(
            "duplicate {} retry refused; original artifact/state preserved",
            input.operation
        )),
    });
}

pub struct UsageMetadata<'a> {
    pub batch_id: &'a str,
    pub currency_unit: &'a str,
    pub source: &'a str,
    pub timestamp: &'a str,
}

fn validate_usage_input(campaign: &CampaignState, usage: &UsageMetadata<'_>) -> Result<()> {
    ensure!(
        campaign
            .batches
            .iter()
            .any(|batch| batch.batch_id == usage.batch_id),
        "unknown campaign batch {}",
        usage.batch_id
    );
    ensure!(
        !usage.currency_unit.trim().is_empty(),
        "usage currency unit must be nonempty"
    );
    ensure!(
        !usage.source.trim().is_empty(),
        "usage source must be nonempty"
    );
    ensure!(
        valid_timestamp(usage.timestamp),
        "usage timestamp must be timezone-aware"
    );
    Ok(())
}

fn ledger_entry(campaign: &CampaignState, usage: &UsageMetadata<'_>, kind: &str) -> LedgerEntry {
    LedgerEntry {
        sequence: campaign.ledger.len() as u64 + 1,
        kind: kind.to_string(),
        batch_id: Some(usage.batch_id.to_string()),
        amount_microcredits: None,
        currency_unit: usage.currency_unit.to_string(),
        source: usage.source.to_string(),
        timestamp: usage.timestamp.to_string(),
        note: None,
    }
}

pub fn record_usage(
    campaign: &mut CampaignState,
    usage: UsageMetadata<'_>,
    amount_microcredits: Option<u64>,
) -> Result<()> {
    validate_usage_input(campaign, &usage)?;
    if let Some(first) = campaign.ledger.first() {
        ensure!(
            first.currency_unit == usage.currency_unit,
            "usage currency unit does not match campaign ledger"
        );
    }
    let kind = if amount_microcredits.is_some() {
        "usage_observed"
    } else {
        "usage_unknown"
    };
    let mut entry = ledger_entry(campaign, &usage, kind);
    entry.amount_microcredits = amount_microcredits;
    campaign.ledger.push(entry);
    Ok(())
}

pub fn reconcile_usage(campaign: &mut CampaignState, usage: UsageMetadata<'_>) -> Result<()> {
    validate_usage_input(campaign, &usage)?;
    let mut entry = ledger_entry(campaign, &usage, "reconciliation");
    entry.note = Some("operator reviewed unknown usage; no amount is inferred".to_string());
    campaign.ledger.push(entry);
    Ok(())
}
