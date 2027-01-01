"""Run both guarded commands to Agoge's real provenance boundary, offline."""

import hashlib
import json
import os
import signal
import sys
from pathlib import Path
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

from agoge_forger.artifacts.safetensors_io import write_artifact_index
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
        out = Path(config.output_dir) / config.run_name
        metadata = out / "euthymia_handoff.json"
        assert json.loads(metadata.read_bytes()) == {
            "objective": "sft",
            "manifest_sha256": args[args.index("--manifest-sha256") + 1],
            "split_manifest_sha256": digest(originals[2]),
        }
        index = json.loads(
            Path(write_artifact_index(str(out), producer_provenance)).read_bytes()
        )
        assert any(
            entry["file"] == metadata.name
            and entry["sha256"] == digest(metadata.read_bytes())
            for entry in index["artifacts"]
        )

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


def expect_invalid_path(root, name, message):
    with TestCase().assertRaisesRegex(ValueError, message):
        agoge_train.training_directories(
            SimpleNamespace(output_dir=root, run_name=name)
        )


def check_output_paths():
    Path("runs").mkdir()
    Path("run-alias").symlink_to(Path("runs").resolve(), target_is_directory=True)
    for root, name in [
        ("runs", "trial"),
        ("run-alias", "trial"),
        ("runs/trial/nested", "trial"),
        ("runs/first", "telemetry"),
        ("run-alias/first", "telemetry"),
        (".", "runs"),
    ]:
        expect_invalid_path(root, name, "must be disjoint")
    for name in ("../sibling", "first/telemetry", "/absolute", ".", "..", ""):
        expect_invalid_path("adapters", name, "single directory name")
    assert not list(Path("runs").iterdir())

    bundle = Path("existing-adapter")
    bundle.mkdir()
    index = bundle / "artifact_index.json"
    index.write_bytes(b"indexed bundle")
    expect_invalid_path(
        str(bundle / "nested"), "trial", "inside an existing adapter bundle"
    )
    assert list(bundle.iterdir()) == [index]


def check_run_reservations():
    cfg = SimpleNamespace(
        output_dir="first",
        run_name="trial",
        training=SimpleNamespace(
            resume_checkpoint_path=None, resume_from_latest_checkpoint=False
        ),
    )
    other = SimpleNamespace(**{**vars(cfg), "output_dir": "second"})
    handoff = SimpleNamespace(manifest_sha256="a" * 64)
    split = SimpleNamespace(sha256="b" * 64)
    with agoge_train.training_output(cfg, handoff, split):
        metadata = Path("runs/trial/manifest.json")
        metadata.write_bytes(b"first run")
        try:
            with agoge_train.training_output(other, handoff, split):
                raise AssertionError("two adapter roots claimed the same run name")
        except FileExistsError:
            pass
        assert not Path("second/trial").exists()
    assert metadata.read_bytes() == b"first run"
    other.run_name = "occupied"
    Path("second/occupied").mkdir(parents=True)
    try:
        with agoge_train.training_output(other, handoff, split):
            raise AssertionError("existing adapter directory accepted")
    except FileExistsError:
        pass
    assert not Path("runs/occupied").exists()


def check_fifo(manifest, args):
    internal = manifest.parent / "splits/held_out.jsonl"
    internal.unlink()
    os.mkfifo(internal)

    def timed_out(*_):
        raise TimeoutError("admission blocked on the internal holdout FIFO")

    previous = signal.signal(signal.SIGALRM, timed_out)
    signal.alarm(15)
    try:
        agoge_train.main(["train-lora", "--config", "run.yaml", *args])
    except ValueError as error:
        assert "regular file" in str(error), error
    else:
        raise AssertionError("the verifier accepted a FIFO")
    finally:
        signal.alarm(0)
        signal.signal(signal.SIGALRM, previous)


if __name__ == "__main__":
    check_output_paths()
    check_run_reservations()
    manifest = build_freeze()
    membership = Path("membership.json").read_bytes()
    config = (
        "model_id: fixture\nrevision: '" + "a" * 40 + "'\ndataset_path: train.jsonl\n"
    )
    split_args = [
        "--split-manifest",
        str(manifest),
        "--split-manifest-sha256",
        digest(manifest.read_bytes()),
    ]
    for option in (
        "resume_from_latest_checkpoint: true",
        "resume_checkpoint_path: other",
    ):
        Path("run.yaml").write_text(config + option + "\n")
        try:
            agoge_train.main(
                ["train-lora", "--config", "run.yaml", *sys.argv[1:], *split_args]
            )
        except ValueError as error:
            assert "without checkpoint resume" in str(error)
        else:
            raise AssertionError("unbound resume reached Agoge")
    assert not Path("adapters").exists()
    # Native provenance rejects a floating revision after reservation. The
    # corrected invocation below must be able to reuse exactly this run name.
    Path("run.yaml").write_text(
        config.replace("a" * 40, "main") + "run_name: train-lora\n"
    )
    try:
        agoge_train.main(
            ["train-lora", "--config", "run.yaml", *sys.argv[1:], *split_args]
        )
    except ValueError as error:
        assert "revision" in str(error)
    else:
        raise AssertionError("floating revision reached training")
    assert not Path("adapters/train-lora").exists()
    assert not Path("runs/train-lora").exists()
    for command in ("train-lora", "train-qlora"):
        Path("run.yaml").write_text(config + f"run_name: {command}\n")
        check_command(command, manifest, sys.argv[1:])
        assert Path("membership.json").read_bytes() == membership
    check_fifo(manifest, [*sys.argv[1:], *split_args])
