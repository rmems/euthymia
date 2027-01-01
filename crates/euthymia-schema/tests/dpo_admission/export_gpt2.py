"""Write a tiny PEFT export into the runtime test's temporary directory."""

import sys

import torch
from peft import LoraConfig, get_peft_model
from transformers import GPT2Config, GPT2LMHeadModel

model_id, revision, config_path = sys.argv[1:]
torch.manual_seed(0)
base = GPT2Config(
    vocab_size=16, n_positions=16, n_embd=8, n_layer=1, n_head=2,
    bos_token_id=0, eos_token_id=1, name_or_path=model_id, return_dict=False,
    auto_map={"AutoModelForCausalLM": "legacy.GPT2LMHeadModel"},
)
base.to_json_file(config_path)
adapter = LoraConfig(
    task_type="CAUSAL_LM", r=2, target_modules=["c_attn"],
    fan_in_fan_out=True, revision=revision,
)
model = get_peft_model(GPT2LMHeadModel(base), adapter)
model.save_pretrained(".", save_embedding_layers=False)
