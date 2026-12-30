"""Run both guarded commands to Agoge's real provenance boundary, offline."""

import hashlib
import sys
from pathlib import Path
from unittest.mock import patch

from agoge_forger.data.split_contract import materialize_split
from agoge_forger.data.split_schema import (
    SplitMaterializationSpec,
    canonical_json_bytes,
)

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "scripts"))

import agoge_train


def digest(data):
    return hashlib.sha256(data).hexdigest()


def build_freeze():
    train = Path("train.jsonl").read_bytes()
    validation = Path("validation.jsonl").read_bytes()
    internal = {
        "canonical_id": "local-test",
        "lineage_id": "local-test",
        "text": "Local fixture",
    }
    Path("source.jsonl").write_bytes(
        train + validation + canonical_json_bytes(internal) + b"\n"
    )
    spec = SplitMaterializationSpec(
        source_repository="fixture",
        source_revision="a" * 40,
        dataset_version="fixture-1",
        source_path="source.jsonl",
        split_policy={
            "seed": 25,
            "salt": "fixture",
            "weights": {"train": 1, "validation": 1, "held_out": 1},
        },
    )
    materialize_split("source.jsonl", "frozen", spec)
    return Path("frozen/split_manifest.json")


def check_command(command, manifest, args):
    roles = (
        Path("train.jsonl"),
        Path("validation.jsonl"),
        manifest,
        manifest.parent / "splits/held_out.jsonl",
    )
    originals = [path.read_bytes() for path in roles]
    load_config = agoge_train.load_admitted_config
    consumed = []

    def after_snapshot(*params):
        config = load_config(*params)
        for path in roles:
            path.write_bytes(b"changed after admission")
        return config

    def at_trainer(config, producer_provenance):
        train = Path(config.dataset_path)
        consumed.append(train)
        assert train.read_bytes() == originals[0]
        assert train.with_name("validation.jsonl").read_bytes() == originals[1]
        assert config.quantization.load_in_4bit == (command == "train-qlora")
        assert producer_provenance.training_split_sha256 == digest(originals[0])
        assert producer_provenance.training_split_manifest_sha256 == digest(
            originals[2]
        )
        assert producer_provenance.training_split_name == "train"
        assert producer_provenance.revision == "a" * 40

    backend = "lora" if command == "train-lora" else "qlora"
    try:
        with (
            patch.object(agoge_train, "load_admitted_config", after_snapshot),
            patch(f"agoge_forger.train.{backend}.run_training", at_trainer),
        ):
            agoge_train.main(
                [
                    command,
                    "--config",
                    "run.yaml",
                    *args,
                    "--split-manifest",
                    str(manifest),
                    "--split-manifest-sha256",
                    digest(originals[2]),
                ]
            )
    finally:
        for path, data in zip(roles, originals, strict=True):
            path.write_bytes(data)
    assert len(consumed) == 1 and not consumed[0].exists()


if __name__ == "__main__":
    manifest = build_freeze()
    membership = Path("membership.json").read_bytes()
    Path("run.yaml").write_text(
        "model_id: fixture\nrevision: '" + "a" * 40 + "'\ndataset_path: train.jsonl\n"
    )
    for command in ("train-lora", "train-qlora"):
        check_command(command, manifest, sys.argv[1:])
        assert Path("membership.json").read_bytes() == membership
