"""Launch Agoge training from an independently pinned Euthymia handoff."""

from __future__ import annotations

import argparse
import json
import os
import sys
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
from tempfile import TemporaryDirectory

from agoge_sft_gate import (
    Handoff,
    add_handoff_arguments,
    copy_pinned_file,
    load_admitted_config,
)


@dataclass(frozen=True)
class FrozenSplit:
    manifest: Path
    sha256: str

    def stage(self, handoff: Handoff, root: Path) -> Path:
        # The native trainers discover this exact manifest beside splits/train.jsonl.
        # Only the canonical split layout is supported. Never follow manifest paths.
        pins = handoff.partition_pins(
            "euthymia-check-agoge-admission",
            extra=(
                f"--split-manifest={self.manifest}",
                f"--split-manifest-sha256={self.sha256}",
            ),
        )
        copy_pinned_file(self.manifest, root / "split_manifest.json", self.sha256)
        splits = root / "splits"
        splits.mkdir()
        for role, source in (
            ("train", handoff.train),
            ("validation", handoff.validation),
            ("held_out", self.manifest.parent / "splits" / "held_out.jsonl"),
        ):
            copy_pinned_file(source, splits / f"{role}.jsonl", pins[role])
        return splits / "train.jsonl"


def release_unused_output(directory: Path, marker: Path, identity) -> None:
    entries = list(directory.iterdir())
    if entries:
        if entries != [marker] or identity is None:
            return
        if not os.path.samestat(identity, marker.lstat()):
            return
        marker.unlink()
    directory.rmdir()


def require_unbundled_destination(path: Path) -> None:
    # Agoge indexes a bundle recursively. A nested run would invalidate it.
    markers = ("artifact_index.json", "adapter_config.json", "euthymia_handoff.json")
    for parent in path.parents:
        if any((parent / name).exists() for name in markers):
            raise ValueError("Run destination is inside an existing adapter bundle")


def training_directories(cfg) -> tuple[Path, Path]:
    name = Path(cfg.run_name)
    if not name.name or name.name != cfg.run_name or name.name == "..":
        raise ValueError("A guarded run name must be a single directory name")
    metadata_root = Path("runs").resolve()
    # Keep the leaf unresolved: even a dangling metadata symlink must block mkdir.
    metadata = metadata_root / name
    out = (Path(cfg.output_dir) / name).resolve()
    if out.is_relative_to(metadata_root) or metadata_root.is_relative_to(out):
        raise ValueError("Adapter and run metadata directories must be disjoint")
    require_unbundled_destination(out)
    require_unbundled_destination(metadata)
    return out, metadata


@contextmanager
def reserved_metadata(directory: Path):
    directory.mkdir(parents=True, exist_ok=False)
    identity = directory.stat()
    try:
        yield
    except BaseException as error:
        try:
            if os.path.samestat(identity, directory.lstat()) and not any(
                directory.iterdir()
            ):
                directory.rmdir()
        except OSError as cleanup:
            error.add_note(f"Could not release unused metadata directory: {cleanup}")
        raise


@contextmanager
def training_output(cfg, handoff: Handoff, split: FrozenSplit):
    if (
        cfg.training.resume_checkpoint_path is not None
        or cfg.training.resume_from_latest_checkpoint
    ):
        raise ValueError(
            "Euthymia training requires a fresh run without checkpoint resume"
        )
    # Reserve a fresh adapter directory so existing weights cannot acquire new provenance.
    out, metadata = training_directories(cfg)
    with reserved_metadata(metadata), reserved_adapter(out, handoff, split):
        yield


@contextmanager
def reserved_adapter(out: Path, handoff: Handoff, split: FrozenSplit):
    out.mkdir(parents=True, exist_ok=False)
    marker = out / "euthymia_handoff.json"
    identity = None
    try:
        with marker.open("x", encoding="utf-8") as target:
            identity = os.fstat(target.fileno())
            json.dump(
                {
                    "objective": "sft",
                    "manifest_sha256": handoff.manifest_sha256,
                    "split_manifest_sha256": split.sha256,
                },
                target,
                indent=2,
            )
            target.write("\n")
        yield
    except BaseException as error:
        try:
            release_unused_output(out, marker, identity)
        except OSError as cleanup:
            error.add_note(f"Could not release unused adapter directory: {cleanup}")
        raise


def sft_runner(command: str):
    if command == "train-lora":
        from agoge_forger.train.lora import train_lora

        return train_lora
    if command == "train-qlora":
        from agoge_forger.train.qlora import train_qlora

        return train_qlora
    raise ValueError("expected an Agoge SFT training command")


def train_sft(command: str, config: Path, handoff: Handoff, split: FrozenSplit):
    with TemporaryDirectory(prefix="euthymia-agoge-") as directory:
        train = split.stage(handoff, Path(directory))
        cfg = load_admitted_config(config, handoff.train, train)
        train = sft_runner(command)
        with training_output(cfg, handoff, split):
            train(cfg)


def handoff_command(commands, name: str) -> argparse.ArgumentParser:
    sub = commands.add_parser(name)
    sub.add_argument("--config", type=Path, required=True)
    add_handoff_arguments(sub)
    return sub


def parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("train-lora", "train-qlora"):
        sub = handoff_command(commands, name)
        sub.add_argument("--split-manifest", type=Path, required=True)
        sub.add_argument("--split-manifest-sha256", required=True)
    handoff_command(commands, "train-dpo")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> None:
    args = parse_args(argv)
    handoff = Handoff.from_args(args)
    if args.command == "train-dpo":
        handoff.verify("euthymia-check-agoge-dpo-admission")
        raise ValueError(
            "DPO handoff passed admission. Agoge has no pair-aware DPO training "
            "command in the supported version. Training is disabled."
        )
    train_sft(
        args.command,
        args.config,
        handoff,
        FrozenSplit(args.split_manifest, args.split_manifest_sha256),
    )


if __name__ == "__main__":
    try:
        main()
    except (ImportError, OSError, ValueError) as error:
        sys.exit(str(error))
