use std::{
    env, fs,
    process::{Command, Output},
};

use safetensors::tensor::{Dtype, TensorView, serialize};
use serde_json::json;

use super::{ParentFixture, assert_passed, assert_rejected};

const BASE: &str = "base-config.json";
const Q: &str = "base_model.model.model.layers.0.self_attn.q_proj";
const V: &str = "base_model.model.model.layers.0.self_attn.v_proj";

fn fixture() -> ParentFixture {
    let mut f = ParentFixture::new();
    f.config["target_modules"] = json!(["q_proj", "v_proj"]);
    f.config["lora_alpha"] = json!(4);
    f.stage();
    let base = json!({
        "model_type": "llama", "vocab_size": 16, "hidden_size": 8,
        "intermediate_size": 16, "num_hidden_layers": 1, "num_attention_heads": 2,
        "num_key_value_heads": 2, "max_position_embeddings": 16
    });
    f.binding["schema_version"] = json!("euthymia.agoge-dpo-parent.v2");
    f.binding["base_config_sha256"] = f.dpo.write(BASE, &base.to_string());
    f
}

fn weights(f: &mut ParentFixture, modules: &[&str], width: usize) {
    let a = 0.25_f32.to_le_bytes().repeat(2 * width);
    let b = 0.5_f32.to_le_bytes().repeat(8 * 2);
    let tensors = modules.iter().flat_map(|module| {
        [
            (
                format!("{module}.lora_A.weight"),
                TensorView::new(Dtype::F32, vec![2, width], &a).unwrap(),
            ),
            (
                format!("{module}.lora_B.weight"),
                TensorView::new(Dtype::F32, vec![8, 2], &b).unwrap(),
            ),
        ]
    });
    f.index["artifacts"][1] = f.weight_entry(&serialize(tensors, None).unwrap());
    f.pin_index();
}

fn run(f: &ParentFixture) -> Output {
    f.command(None)
        .args(["--base-config", BASE])
        .output()
        .unwrap()
}

#[test]
fn requires_the_reviewed_config_and_runtime_mode_together() {
    let mut f = fixture();
    assert_rejected(f.run(None), "v2 requires");
    let pin = f
        .binding
        .as_object_mut()
        .unwrap()
        .remove("base_config_sha256")
        .unwrap();
    assert_rejected(run(&f), "v2 requires");
    f.binding["base_config_sha256"] = pin;
    f.dpo.write(BASE, "{}");
    assert_rejected(run(&f), "base model config SHA-256");
    f.binding["schema_version"] = json!("euthymia.agoge-dpo-parent.v1");
    assert_rejected(run(&f), "v1 is structural only");
}

#[test]
fn rejects_an_explicit_null_base_config_pin_in_a_v1_binding() {
    let mut f = ParentFixture::new();
    f.stage();
    assert_passed(f.run(None));
    f.binding["base_config_sha256"] = serde_json::Value::Null;
    assert_rejected(f.run(None), "invalid DPO parent binding");
}

#[test]
fn fails_before_python_on_invalid_adapter_or_release_evidence() {
    let mut f = fixture();
    weights(&mut f, &[Q, V], 8);
    f.dpo.write(super::WEIGHTS, "changed");
    assert_rejected(run(&f), "indexed size");
    f.dpo.write("membership.json", "{}");
    assert_rejected(run(&f), "membership");
}

#[test]
fn rejects_oversized_base_configs_before_python() {
    let mut f = fixture();
    f.binding["base_config_sha256"] = f.dpo.write(BASE, &" ".repeat(1024 * 1024 + 1));
    assert_rejected(run(&f), "base model config exceeds 1 MiB");
}

#[test]
#[ignore = "requires local CPU PyTorch, Transformers and PEFT"]
fn rejects_ambiguous_and_mistyped_lora_options() {
    let mut f = fixture();
    weights(&mut f, &[Q, V], 8);
    let config = f.config.to_string();
    for (extra, diagnostic) in [
        (r#""lora_alpha":2"#, "duplicate adapter configuration field"),
        (r#""use_rslora":"false""#, "JSON booleans"),
        (r#""lora_dropout":1.5"#, "must be a probability"),
    ] {
        let raw = format!("{{{extra},{}", &config[1..]);
        f.index["artifacts"][0] = json!({"file": super::CONFIG, "size_bytes": raw.len(), "sha256": f.dpo.write(super::CONFIG, &raw)});
        f.pin_index();
        assert_rejected(run(&f), diagnostic);
    }
}

#[test]
#[ignore = "requires local CPU PyTorch, Transformers and PEFT"]
fn loads_a_real_cpu_adapter_and_runs_a_forward_pass() {
    let mut f = fixture();
    weights(&mut f, &[Q, V], 8);
    // Sibling files in the supplied directory cannot influence PEFT's selection.
    f.dpo.write("config.json", "unrelated");
    assert_passed(run(&f));
}

#[test]
#[ignore = "requires local CPU PyTorch, Transformers and PEFT"]
fn loads_a_peft_export_with_gpt2_conv1d_orientation() {
    let mut f = fixture();
    let dir = f.dpo.dir.path();
    let python = env::var_os("EUTHYMIA_RUNTIME_PYTHON").unwrap_or_else(|| "python".into());
    let export = Command::new(python)
        .args(["-I", "-B", "-c", include_str!("export_gpt2.py")])
        .args([super::MODEL, super::REVISION, BASE])
        .current_dir(dir)
        .env("HF_HUB_OFFLINE", "1")
        .env("CUDA_VISIBLE_DEVICES", "-1")
        .output()
        .unwrap();
    assert_passed(export);
    let config: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join(super::CONFIG)).unwrap()).unwrap();
    assert_eq!(config["fan_in_fan_out"], true);
    f.binding["base_config_sha256"] = json!(super::sha(&fs::read(dir.join(BASE)).unwrap()));
    for (index, name) in [super::CONFIG, super::WEIGHTS].iter().enumerate() {
        let bytes = fs::read(dir.join(name)).unwrap();
        f.index["artifacts"][index] =
            json!({"file": name, "size_bytes": bytes.len(), "sha256": super::sha(&bytes)});
    }
    f.pin_index();
    assert_passed(run(&f));
}

#[test]
#[ignore = "requires local CPU PyTorch, Transformers and PEFT"]
fn rejects_resealed_missing_extra_and_wrong_width_runtime_weights() {
    let mut f = fixture();
    for (modules, width, error) in [
        (vec![Q], 8, "inventory"),
        (vec![Q, V, "base_model.model.spurious"], 8, "inventory"),
        (vec![Q, V], 7, "PEFT could not load"),
    ] {
        weights(&mut f, &modules, width);
        assert_rejected(run(&f), error);
    }
}

#[test]
#[ignore = "requires local CPU PyTorch, Transformers and PEFT"]
fn rejects_a_declared_target_that_peft_would_skip() {
    let mut f = fixture();
    f.config["target_modules"] = json!(["q_proj", "absent_proj"]);
    f.stage();
    weights(&mut f, &[Q], 8);
    assert_rejected(run(&f), "declared LoRA target is absent");
}

#[test]
#[ignore = "requires local CPU PyTorch, Transformers and PEFT"]
fn reports_nonfinite_weights_before_comparing_tensors() {
    let mut f = fixture();
    weights(&mut f, &[Q, V], 8);
    let mut bytes = std::fs::read(f.dpo.dir.path().join(super::WEIGHTS)).unwrap();
    bytes
        .last_chunk_mut::<4>()
        .unwrap()
        .copy_from_slice(&f32::NAN.to_le_bytes());
    f.index["artifacts"][1] = f.weight_entry(&bytes);
    f.pin_index();
    assert_rejected(run(&f), "adapter contains nonfinite weights");
}
