use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use euthymia_schema::enums::{HYPERAGENT_MODELS, OPENROUTER_MODEL};

use crate::{GenerationConfig, lowercase_sha256, sha256_hex, valid_calendar_date};

pub const RIGHTS_REGISTRY_SCHEMA: &str = "euthymia-teacher-channels-v2";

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
pub struct ModelRights {
    pub permissions: ChannelPermissions,
    pub expected_model_revision: Option<String>,
    pub review_reference: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HyperagentRights {
    #[serde(deserialize_with = "unique_models")]
    pub models: BTreeMap<String, ModelRights>,
}

fn unique_models<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, ModelRights>, D::Error> {
    struct Models;
    impl<'de> serde::de::Visitor<'de> for Models {
        type Value = BTreeMap<String, ModelRights>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("unique Hyperagent model labels")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut models = BTreeMap::new();
            while let Some(label) = map.next_key::<String>()? {
                if models.contains_key(&label) {
                    return Err(serde::de::Error::custom(format!(
                        "duplicate Hyperagent label {label}"
                    )));
                }
                models.insert(label, map.next_value()?);
            }
            Ok(models)
        }
    }
    deserializer.deserialize_map(Models)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Channels {
    pub hyperagent: HyperagentRights,
    pub openrouter: ChannelRights,
    pub merge_gateway: ChannelRights,
    pub deepseek_api: ChannelRights,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RightsRegistry {
    pub schema: String,
    pub channels: Channels,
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
        let models = &self.channels.hyperagent.models;
        ensure!(
            models.len() == HYPERAGENT_MODELS.len()
                && HYPERAGENT_MODELS.iter().all(|m| models.contains_key(*m)),
            "rights registry must contain exactly the Hyperagent roster"
        );
        for (label, model) in models {
            ensure!(
                !model.review_reference.trim().is_empty(),
                "missing review reference for {label}"
            );
            model.permissions.validate(label)?;
        }
        ensure!(
            self.channels.openrouter.expected_model_identity.as_deref() == Some(OPENROUTER_MODEL),
            "expected exact OpenRouter 1017 model"
        );
        self.channels
            .openrouter
            .permissions
            .validate("openrouter")?;
        self.channels
            .merge_gateway
            .permissions
            .validate("merge_gateway")?;
        self.channels
            .deepseek_api
            .permissions
            .validate("deepseek_api")
    }

    pub fn require_generation(&self, config: &GenerationConfig) -> Result<&ModelRights> {
        let teacher = &config.teacher;
        ensure!(
            teacher.channel == "hyperagent",
            "expected direct Hyperagent"
        );
        let label = &teacher.model_identity;
        let model = self
            .channels
            .hyperagent
            .models
            .get(label)
            .with_context(|| format!("missing Hyperagent rights for {label}"))?;
        ensure!(
            model.permissions.generation.status == RightsStatus::Approved,
            "rights for hyperagent {label} do not approve generation"
        );
        ensure!(
            model.expected_model_revision == teacher.model_revision,
            "rights registry expected model revision does not match the owner config"
        );
        Ok(model)
    }
}

impl ChannelPermissions {
    fn validate(&self, channel: &str) -> Result<()> {
        for (name, permission) in [
            ("generation", &self.generation),
            ("distillation", &self.distillation),
            ("redistribution", &self.redistribution),
        ] {
            validate_permission(PermissionContext { channel, name }, permission)?;
        }
        Ok(())
    }

    pub fn training_or_export_approved(&self) -> bool {
        self.distillation.status == RightsStatus::Approved
            && self.redistribution.status == RightsStatus::Approved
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
