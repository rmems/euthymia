"""CPU loader invoked by the parent verifier on its private, verified snapshot."""

import json
import sys
from pathlib import Path

import torch
from peft import LoraConfig, PeftModel, get_peft_model_state_dict
from safetensors import safe_open
from transformers import AutoConfig, AutoModelForCausalLM


class VerificationError(ValueError):
    """A diagnostic safe to return to a release reviewer."""


def plain_lora_config(directory):
    raw = json.loads((directory / "adapter_config.json").read_bytes())
    # Accept ordinary PEFT exports including their serialized default fields.
    # Specialized tuners and initializers require a separate runtime contract.
    supported = {
        "base_model_name_or_path", "revision", "task_type", "peft_type",
        "r", "target_modules", "lora_alpha", "lora_dropout", "use_rslora",
        "inference_mode", "peft_version",
    }
    defaults = LoraConfig().to_dict()
    for key, value in raw.items():
        if key not in supported and (key not in defaults or defaults[key] != value):
            raise VerificationError("unsupported runtime LoRA configuration")
    targets = raw.get("target_modules")
    if not isinstance(targets, list) or not targets or not all(
        isinstance(name, str) and name.strip() for name in targets
    ):
        raise VerificationError("runtime requires a list of explicit target modules")
    return LoraConfig(**raw)


@torch.inference_mode()
def verify(directory):
    config = AutoConfig.from_pretrained(
        directory / "base", local_files_only=True, trust_remote_code=False
    )
    if getattr(config, "quantization_config", None) or getattr(config, "auto_map", None):
        raise VerificationError("runtime requires a built-in, unquantized base architecture")
    lora = plain_lora_config(directory)
    with torch.device("cpu"):
        base = AutoModelForCausalLM.from_config(
            config, trust_remote_code=False, attn_implementation="eager", dtype=torch.float32
        )
    # PEFT accepts a list if even one target matches. Require all declared targets.
    names = set(dict(base.named_modules()))
    for target in lora.target_modules:
        if not any(name == target or name.endswith("." + target) for name in names):
            raise VerificationError("a declared LoRA target is absent from the base model")
    try:
        model = PeftModel.from_pretrained(
            base, str(directory), config=lora, local_files_only=True,
            is_trainable=False, torch_device="cpu",
        ).eval()
    except (RuntimeError, ValueError) as error:
        raise VerificationError("PEFT could not load the adapter into the base model") from error
    loaded = get_peft_model_state_dict(model, save_embedding_layers=False)
    with safe_open(directory / "adapter_model.safetensors", framework="pt", device="cpu") as saved:
        if set(loaded) != set(saved.keys()):
            raise VerificationError("adapter module inventory differs from the base runtime")
        for name, actual in loaded.items():
            expected = saved.get_tensor(name)
            if actual.device.type != "cpu" or not torch.equal(actual.float(), expected.float()):
                raise VerificationError("loaded adapter tensor differs from the reviewed weights")
            if not torch.isfinite(actual).all():
                raise VerificationError("adapter contains nonfinite weights")

    logits = model(input_ids=torch.tensor([[0, 0]], device="cpu"), use_cache=False).logits
    if logits.shape[:2] != (1, 2) or logits.device.type != "cpu" or not torch.isfinite(logits).all():
        raise VerificationError("CPU forward pass did not produce finite logits")


if __name__ == "__main__":
    torch.manual_seed(0)
    try:
        verify(Path(sys.argv[1]))
    except VerificationError as error:
        sys.exit(f"Euthymia: {error}")
    except Exception as error:
        sys.exit(f"Euthymia: could not verify the supplied configuration ({type(error).__name__})")
    print("adapter verified")
