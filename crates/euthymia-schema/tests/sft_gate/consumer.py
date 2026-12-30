"""Exercise the guarded public Python API against the installed Agoge loader."""

import json
import stat
import sys
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "scripts"))

from agoge_sft_gate import SftHandoff, admitted_sft_inputs


def expect_rejection(handoff, verifier, message):
    try:
        with admitted_sft_inputs(Path("run.yaml"), handoff, verifier=verifier):
            raise AssertionError("invalid release reached the consumer")
    except ValueError as error:
        assert message in str(error), str(error)


def check_config_selection(handoff, verifier):
    config = Path("run.yaml")
    original = config.read_bytes()
    try:
        config.write_text("model_id: fixture\ndataset_path: validation.jsonl\n")
        expect_rejection(handoff, verifier, "dataset_path")
        config.write_text(
            "model_id: fixture\ndataset_path: train.jsonl\ndataset_text_field: lineage_id\n"
        )
        expect_rejection(handoff, verifier, "dataset_text_field")
    finally:
        config.write_bytes(original)


def check_changed_source(handoff, verifier, partition):
    original_pins = SftHandoff.partition_pins
    source = getattr(handoff, partition)
    original = source.read_bytes()

    def replace_after_verification(self, executable):
        pins = original_pins(self, executable)
        source.write_bytes(b"substituted after verification\n")
        return pins

    try:
        with patch.object(SftHandoff, "partition_pins", replace_after_verification):
            expect_rejection(handoff, verifier, f"{partition} SHA-256 changed")
    finally:
        source.write_bytes(original)


def check_consumer(handoff, verifier):
    from agoge_forger.data.datasets import load_jsonl_dataset

    original = [path.read_bytes() for path in (handoff.train, handoff.validation)]
    benchmark = handoff.benchmark_membership.read_bytes()
    with admitted_sft_inputs(Path("run.yaml"), handoff, verifier=verifier) as inputs:
        paths = [Path(inputs.config.dataset_path), inputs.validation_path]
        assert inputs.config.dataset_text_field == "text"
        handoff.train.write_text("changed after configuration")
        handoff.validation.write_text("changed after configuration")
        for path, expected in zip(paths, original, strict=True):
            assert not path.stat().st_mode & stat.S_IWUSR
            assert path.read_bytes() == expected
            assert list(load_jsonl_dataset(str(path))) == [json.loads(expected)]
    assert all(not path.exists() for path in paths)
    assert handoff.benchmark_membership.read_bytes() == benchmark
    assert not any(module.startswith("agoge_forger.train.") for module in sys.modules)


if __name__ == "__main__":
    verifier, pin = sys.argv[1:]
    handoff = SftHandoff(
        manifest=Path("handoff.json"),
        manifest_sha256=pin,
        admitted=Path("admitted.jsonl"),
        admission_report=Path("admission.json"),
        rights_evidence=Path("rights.txt"),
        benchmark_membership=Path("membership.json"),
        train=Path("train.jsonl"),
        validation=Path("validation.jsonl"),
    )
    check_config_selection(handoff, verifier)
    for partition in ("train", "validation"):
        check_changed_source(handoff, verifier, partition)
    check_consumer(handoff, verifier)
