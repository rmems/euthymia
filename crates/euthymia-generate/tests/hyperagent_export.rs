pub mod hyperagent_support;

use std::fs;
use std::path::Path;

use hyperagent_support::*;
use serde_json::Value;

fn assert_rights_rejected(config: &Path, state: &Path, raw: &Path, rights: &Path) {
    let output = run_generate(&export_args(
        ExportCli {
            config,
            state,
            raw,
            rights,
        },
        "batch-000001",
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("do not approve generation"));
}

fn assert_pack_exported(config: &Path, state: &Path, raw: &Path, rights: &Path) {
    let cli = ExportCli {
        config,
        state,
        raw,
        rights,
    };
    assert_success(&run_generate(&export_args(cli, "batch-000001")));
    let pack_text = fs::read_to_string(raw.join("batch-000001-export/task-pack.json")).unwrap();
    let pack: Value = serde_json::from_str(&pack_text).unwrap();
    assert_eq!(pack["tasks"].as_array().unwrap().len(), 3);
    assert!(
        fs::read_to_string(raw.join("batch-000001-export/download-instructions.md"))
            .unwrap()
            .contains("no live generation")
    );
    assert_eq!(pack["model_identity"], "DeepSeek V4.1 Flash");
}

#[test]
fn exact_channel_rights_gate_export_and_are_never_inherited() {
    let temp = tempfile::tempdir().unwrap();
    let config = write_config(temp.path());
    let raw = temp.path().join("raw");
    fs::create_dir(&raw).unwrap();
    let state = temp.path().join("state");
    assert_success(&run_generate(&plan_args(&config, &state)));
    for rights in [
        workspace_root().join("rights/teacher-channels.v2.json"),
        write_rights(temp.path(), "approved", true),
    ] {
        assert_rights_rejected(&config, &state, &raw, &rights);
    }
    assert!(!raw.join("batch-000001-export").exists());

    let approved = write_rights(temp.path(), "approved", false);
    assert_pack_exported(&config, &state, &raw, &approved);
    let retry = run_generate(&export_args(
        ExportCli {
            config: &config,
            state: &state,
            raw: &raw,
            rights: &approved,
        },
        "batch-000001",
    ));
    assert!(!retry.status.success());
    assert!(String::from_utf8_lossy(&retry.stderr).contains("already has an exported task pack"));
    let report = report_json(&config, &state);
    assert!(
        report.to_string().contains("retry_refused"),
        "duplicate export retry is auditable in the ledger"
    );
}

#[test]
fn hyperagent_task_pack_prompts_use_seed_driven_scenario_generation() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let config: euthymia_generate::GenerationConfig =
        serde_json::from_str(&fs::read_to_string(&fixture.config).unwrap()).unwrap();
    let taxonomy = euthymia_generate::taxonomy::load_taxonomy(&config, &workspace_root()).unwrap();
    let plan = euthymia_generate::plan::build_plan(
        &taxonomy,
        config.campaign.target_candidates,
        config.campaign.batch_size,
        config.seed,
    )
    .unwrap();
    let slots = plan.slots(0, 3).unwrap();
    for (task, slot) in fixture.pack["tasks"].as_array().unwrap().iter().zip(&slots) {
        assert_eq!(
            task["user_message"],
            euthymia_generate::procedural::slot_user_message(slot, config.seed)
        );
    }
}

#[test]
fn serialized_task_pack_over_input_limit_fails_before_export_commit() {
    let temp = tempfile::tempdir().unwrap();
    let config = write_config(temp.path());
    mutate_json_file(&config, |config_json| {
        config_json["limits"]["max_task_bytes"] = 4096.into();
        config_json["limits"]["max_input_bytes"] = 4096.into();
    });
    let rights = write_rights(temp.path(), "approved", false);
    let state = temp.path().join("oversize-state");
    let raw = temp.path().join("oversize-raw");
    fs::create_dir(&raw).unwrap();
    assert_success(&run_generate(&plan_args(&config, &state)));

    let output = run_generate(&export_args(
        ExportCli {
            config: &config,
            state: &state,
            raw: &raw,
            rights: &rights,
        },
        "batch-000001",
    ));

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("serialized task pack"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!raw.join("batch-000001-export").exists());
    let report = report_json(&config, &state);
    assert_eq!(report["telemetry"]["exported"], 0);
    assert_eq!(report["budget"]["ledger"].as_array().unwrap().len(), 0);
}
