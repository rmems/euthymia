"""CPU loader invoked by the parent verifier on its private, verified snapshot."""

import json
import math
import sys
from pathlib import Path

import torch
from peft import LoraConfig, PeftModel, get_peft_model_state_dict
from safetensors import safe_open
from transformers import AutoConfig, AutoModelForCausalLM


class VerificationError(ValueError):
    """A diagnostic safe to return to a release reviewer."""


def require(condition, message):
    if not condition:
        raise VerificationError(message)


SUPPORTED_LORA_FIELDS = {
    "base_model_name_or_path", "revision", "task_type", "peft_type",
    "r", "target_modules", "lora_alpha", "lora_dropout", "use_rslora",
    "inference_mode", "peft_version", "fan_in_fan_out",
}


def explicit_targets(targets):
    if not isinstance(targets, list) or not targets:
        return False
    return all(isinstance(name, str) and name.strip() for name in targets)


def unique_fields(pairs):
    fields = dict(pairs)
    require(len(fields) == len(pairs), "duplicate adapter configuration field")
    return fields


def finite_number(value):
    return type(value) in (int, float) and math.isfinite(value)


def check_lora_options(raw):
    for key in {"inference_mode", "fan_in_fan_out", "use_rslora"} & raw.keys():
        require(isinstance(raw[key], bool), "LoRA flags require JSON booleans")
    require(finite_number(raw.get("lora_alpha", 8)), "LoRA alpha must be finite and numeric")
    dropout = raw.get("lora_dropout", 0)
    require(finite_number(dropout) and 0 <= dropout <= 1, "LoRA dropout must be a probability")


def plain_lora_config(directory):
    raw = json.loads((directory / "adapter_config.json").read_bytes(), object_pairs_hook=unique_fields)
    check_lora_options(raw)
    # PEFT exports its defaults as well. Only forward explicitly supported fields.
    defaults = LoraConfig().to_dict()
    for key in raw.keys() - SUPPORTED_LORA_FIELDS:
        require(key in defaults and defaults[key] == raw[key], "unsupported runtime LoRA configuration")
    require(explicit_targets(raw.get("target_modules")), "runtime requires a list of explicit target modules")
    return LoraConfig(**{key: raw[key] for key in raw.keys() & SUPPORTED_LORA_FIELDS})


def build_base(directory):
    config = AutoConfig.from_pretrained(
        directory / "base", local_files_only=True, trust_remote_code=False
    )
    if getattr(config, "quantization_config", None) is not None:
        raise VerificationError("runtime requires a built-in, unquantized base architecture")
    # Some causal LMs read the config default again in their nested backbone.
    config.return_dict = True
    with torch.device("cpu"):
        return AutoModelForCausalLM.from_config(
            config, trust_remote_code=False, attn_implementation="eager", dtype=torch.float32
        )


def check_targets(base, targets):
    # PEFT accepts a list if even one target matches. Require all declared targets.
    names = dict(base.named_modules())
    for target in targets:
        if not any(name == target or name.endswith("." + target) for name in names):
            raise VerificationError("a declared LoRA target is absent from the base model")


def load_adapter(base, directory, lora):
    check_targets(base, lora.target_modules)
    try:
        return PeftModel.from_pretrained(
            base, str(directory), config=lora, local_files_only=True,
            is_trainable=False, torch_device="cpu",
        ).eval()
    except (RuntimeError, ValueError) as error:
        raise VerificationError("PEFT could not load the adapter into the base model") from error


def check_tensor(actual, expected):
    require(actual.device.type == "cpu", "adapter tensor is outside CPU memory")
    require(torch.isfinite(expected).all(), "adapter contains nonfinite weights")
    require(torch.isfinite(actual).all(), "adapter contains nonfinite weights")
    require(torch.equal(actual.float(), expected.float()), "loaded adapter tensor differs from the reviewed weights")


def check_weights(model, directory):
    loaded = get_peft_model_state_dict(model, save_embedding_layers=False)
    with safe_open(directory / "adapter_model.safetensors", framework="pt", device="cpu") as saved:
        require(set(loaded) == set(saved.keys()), "adapter module inventory differs from the base runtime")
        for name, actual in loaded.items():
            check_tensor(actual, saved.get_tensor(name))


def check_forward_pass(model):
    logits = model(input_ids=torch.tensor([[0, 0]], device="cpu"), use_cache=False, return_dict=True).logits
    require(logits.device.type == "cpu", "forward pass ran outside CPU memory")
    require(logits.shape[:2] == (1, 2), "unexpected CPU forward pass output")
    require(torch.isfinite(logits).all(), "CPU forward pass did not produce finite logits")


@torch.inference_mode()
def verify(directory):
    lora = plain_lora_config(directory)
    model = load_adapter(build_base(directory), directory, lora)
    check_weights(model, directory)
    check_forward_pass(model)


if __name__ == "__main__":
    directory = Path(sys.argv[1])
    verdict = directory / "runtime-verdict.txt"
    torch.manual_seed(0)
    try:
        verify(directory)
    except VerificationError as error:
        verdict.write_text(str(error), encoding="utf-8")
        sys.exit(1)
    except Exception as error:
        verdict.write_text(f"could not verify the supplied configuration ({type(error).__name__})", encoding="utf-8")
        sys.exit(1)
    verdict.write_text("adapter verified", encoding="utf-8")
