use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::{lowercase_sha256, sha256_hex, valid_calendar_date};

pub const RIGHTS_REGISTRY_SCHEMA: &str = "euthymia-teacher-channels-v1";
pub const CHANNELS: [&str; 5] = [
    "hyperagent_web",
    "hyperagent_mcp_thread",
    "openrouter",
    "merge_gateway",
    "deepseek_api",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RightsStatus {
    NotAssessed,
    Approved,
    Denied,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permission {
    pub status: RightsStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terms_reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terms_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelPermissions {
    pub generation: Permission,
    pub distillation: Permission,
    pub redistribution: Permission,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelRights {
    pub permissions: ChannelPermissions,
    pub expected_model_identity: Option<String>,
    pub expected_model_revision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RightsRegistry {
    pub schema: String,
    pub channels: BTreeMap<String, ChannelRights>,
}

pub struct LoadedRights {
    pub registry: RightsRegistry,
    pub sha256: String,
}

struct PermissionContext<'a> {
    channel: &'a str,
    name: &'a str,
}

fn validate_permission(context: PermissionContext<'_>, permission: &Permission) -> Result<()> {
    let channel = context.channel;
    let name = context.name;
    if permission.status == RightsStatus::Approved {
        for (field, value) in [
            ("terms_reference", permission.terms_reference.as_deref()),
            ("approver", permission.approver.as_deref()),
            ("approval_date", permission.approval_date.as_deref()),
        ] {
            ensure!(
                value.is_some_and(|text| !text.trim().is_empty()),
                "{channel}.{name}.{field} is required when approved"
            );
        }
        ensure!(
            permission
                .terms_sha256
                .as_deref()
                .is_some_and(lowercase_sha256),
            "{channel}.{name}.terms_sha256 must be lowercase SHA-256 when approved"
        );
        ensure!(
            permission
                .approval_date
                .as_deref()
                .is_some_and(valid_calendar_date),
            "{channel}.{name}.approval_date must be a real YYYY-MM-DD date when approved"
        );
    }
    Ok(())
}

impl RightsRegistry {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == RIGHTS_REGISTRY_SCHEMA,
            "unknown teacher rights registry schema"
        );
        ensure!(
            self.channels.len() == CHANNELS.len()
                && CHANNELS
                    .iter()
                    .all(|channel| self.channels.contains_key(*channel)),
            "rights registry must contain exactly the five known channel entries"
        );
        for channel in CHANNELS {
            let entry = &self.channels[channel];
            validate_permission(
                PermissionContext {
                    channel,
                    name: "generation",
                },
                &entry.permissions.generation,
            )?;
            validate_permission(
                PermissionContext {
                    channel,
                    name: "distillation",
                },
                &entry.permissions.distillation,
            )?;
            validate_permission(
                PermissionContext {
                    channel,
                    name: "redistribution",
                },
                &entry.permissions.redistribution,
            )?;
        }
        Ok(())
    }

    pub fn channel(&self, channel: &str) -> Result<&ChannelRights> {
        self.channels.get(channel).ok_or_else(|| {
            anyhow::anyhow!("rights registry has no exact entry for channel {channel}")
        })
    }

    pub fn generation_approved(&self, channel: &str) -> bool {
        self.channel(channel)
            .is_ok_and(|entry| entry.permissions.generation.status == RightsStatus::Approved)
    }

    pub fn require_generation(&self, channel: &str) -> Result<&ChannelRights> {
        let entry = self.channel(channel)?;
        ensure!(
            entry.permissions.generation.status == RightsStatus::Approved,
            "rights for exact channel {channel} do not approve generation; approval is never inherited"
        );
        Ok(entry)
    }

    pub fn training_or_export_approved(&self, channel: &str) -> bool {
        self.channel(channel).is_ok_and(|entry| {
            entry.permissions.distillation.status == RightsStatus::Approved
                && entry.permissions.redistribution.status == RightsStatus::Approved
        })
    }
}

pub fn load_rights(path: &Path) -> Result<LoadedRights> {
    let bytes = fs::read(path)
        .with_context(|| format!("failed to read teacher rights registry {}", path.display()))?;
    let registry: RightsRegistry = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid teacher rights registry {}", path.display()))?;
    registry.validate()?;
    Ok(LoadedRights {
        registry,
        sha256: sha256_hex(&bytes),
    })
}
