pub mod hyperagent_support;

use std::fs;

use hyperagent_support::*;
use serde_json::Value;

#[test]
fn config_and_registry_reject_old_channels_and_unknown_labels() {
    use euthymia_generate::{GenerationConfig, rights::RightsRegistry};
    let registry: Value = serde_json::from_slice(
        &fs::read(workspace_root().join("rights/teacher-channels.v2.json")).unwrap(),
    )
    .unwrap();
    for channel in ["hyperagent_web", "hyperagent_mcp_thread"] {
        let mut cfg = GenerationConfig::default();
        cfg.teacher.channel = channel.into();
        assert!(cfg.validate().is_err());
        let mut invalid = registry.clone();
        invalid["channels"][channel] = invalid["channels"]["hyperagent"].take();
        assert!(serde_json::from_value::<RightsRegistry>(invalid).is_err());
    }
    for label in [
        "Kimi K3 Fast",
        "DeepSeek V4.1 Flash ",
        "unknown",
        euthymia_schema::enums::OPENROUTER_MODEL,
    ] {
        let mut cfg = GenerationConfig::default();
        cfg.teacher.model_identity = label.into();
        assert!(cfg.validate().is_err());
        let mut invalid = registry.clone();
        let models = &mut invalid["channels"]["hyperagent"]["models"];
        models[label] = models["Kimi K3"].take();
        models.as_object_mut().unwrap().remove("Kimi K3");
        assert!(
            serde_json::from_value::<RightsRegistry>(invalid)
                .unwrap()
                .validate()
                .is_err()
        );
    }
}

#[test]
fn model_approval_is_never_shared() {
    let temp = tempfile::tempdir().unwrap();
    let rights = write_rights(temp.path(), "approved", false);
    let registry = euthymia_generate::rights::load_rights(&rights)
        .unwrap()
        .registry;
    let mut config = euthymia_generate::GenerationConfig::default();
    config.teacher.model_revision = Some(REVISION.into());
    registry.require_generation(&config).unwrap();
    config.teacher.model_revision = None;
    config.teacher.model_identity = "DeepSeek V4.1 Flash 1214".into();
    assert!(registry.require_generation(&config).is_err());
}

#[test]
fn duplicate_label_cannot_replace_a_denial_with_an_approval() {
    use euthymia_generate::rights::RightsRegistry;
    let registry =
        fs::read_to_string(workspace_root().join("rights/teacher-channels.v2.json")).unwrap();
    let mut entry = serde_json::from_str::<Value>(&registry).unwrap()["channels"]["hyperagent"]["models"]["Kimi K3"].take();
    entry["permissions"]["generation"] = permission("denied");
    let denied = entry.to_string();
    entry["permissions"]["generation"] = permission("approved");
    let mut document = serde_json::from_str::<Value>(&registry).unwrap();
    document["channels"]["hyperagent"]["models"]["Kimi K3"] = entry;
    let raw = document.to_string().replacen(
        r#""Kimi K3":"#,
        &format!(r#""Kimi K3": {denied}, "Kimi K3":"#),
        1,
    );
    let error = serde_json::from_str::<RightsRegistry>(&raw).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("duplicate Hyperagent label Kimi K3")
    );
}

#[test]
fn revision_pins_must_match_including_absence() {
    let temp = tempfile::tempdir().unwrap();
    let rights = write_rights(temp.path(), "approved", false);
    let mut registry = euthymia_generate::rights::load_rights(&rights)
        .unwrap()
        .registry;
    let mut config = euthymia_generate::GenerationConfig::default();
    assert!(registry.require_generation(&config).is_err());
    registry
        .channels
        .hyperagent
        .models
        .get_mut(&config.teacher.model_identity)
        .unwrap()
        .expected_model_revision = None;
    registry.require_generation(&config).unwrap();
    config.teacher.model_revision = Some(REVISION.into());
    assert!(registry.require_generation(&config).is_err());
}
