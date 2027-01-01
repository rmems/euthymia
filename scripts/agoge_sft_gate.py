"""Prepare a reviewed Euthymia SFT handoff before loading an Agoge config."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess  # nosec B404 - invokes the operator's trusted verifier without a shell
import sys
from collections.abc import Iterator
from contextlib import contextmanager
from dataclasses import dataclass, fields
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from agoge_forger.config import ExperimentConfig


@dataclass(frozen=True)
class SftHandoff:
    manifest: Path
    manifest_sha256: str
    admitted: Path
    admission_report: Path
    rights_evidence: Path
    benchmark_membership: Path
    train: Path
    validation: Path

    def partition_pins(self, verifier: str | Path) -> dict[str, str]:
        executable = _verifier_executable(verifier)
        command = [str(executable), "--print-partition-pins"]
        for field in fields(self):
            option = field.name.replace("_", "-")
            command.append(f"--{option}={getattr(self, field.name)}")
        # The operator selects the executable independently of the handoff.
        # Each evidence value is a single --option=value argument, never shell input.
        result = subprocess.run(command, shell=False, capture_output=True, check=False)  # nosec B603  # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit.dangerous-subprocess-use-audit, python.lang.security.audit.dangerous-subprocess-use-tainted-env-args.dangerous-subprocess-use-tainted-env-args
        if result.returncode:
            diagnostic = result.stderr.decode("utf-8", errors="replace").rstrip()
            raise ValueError(diagnostic or "SFT admission failed")
        return _partition_pins(result.stdout)


def _command_path(command: str) -> Path:
    found = shutil.which(command)
    if found is None:
        raise FileNotFoundError(f"Verifier executable not found: {command}")
    return Path(found)


def _verifier_executable(verifier: str | Path) -> Path:
    path = _command_path(verifier) if isinstance(verifier, str) else verifier
    executable = path.resolve(strict=True)
    if os.name == "nt" and executable.suffix.lower() != ".exe":
        raise ValueError("Select a native verifier .exe on Windows")
    return executable


def _partition_pins(output: bytes) -> dict[str, str]:
    try:
        pins = json.loads(output)
    except (UnicodeError, ValueError):
        raise ValueError("Verifier returned invalid partition pins JSON") from None
    match pins:
        case {"train": str(train), "validation": str(validation)}:
            if all(re.fullmatch(r"[0-9a-f]{64}", pin) for pin in (train, validation)):
                return {"train": train, "validation": validation}
    raise ValueError("Verifier must return train and validation SHA-256 pins")


@dataclass(frozen=True)
class AdmittedSftInputs:
    """Both paths belong to the admission context and expire on exit."""

    config: ExperimentConfig
    validation_path: Path


def _copy_partition(source: Path, target: Path, expected_digest: str) -> None:
    digest = hashlib.sha256()
    with source.open("rb") as reader, target.open("xb") as writer:
        while chunk := reader.read(1024 * 1024):
            digest.update(chunk)
            writer.write(chunk)
    if digest.hexdigest() != expected_digest:
        raise ValueError(f"{target.stem} SHA-256 changed after admission")
    target.chmod(0o400)


@contextmanager
def admitted_sft_inputs(
    config_path: Path,
    handoff: SftHandoff,
    *,
    verifier: str | Path = "euthymia-check-agoge-admission",
) -> Iterator[AdmittedSftInputs]:
    """Yield Agoge's loaded config and validation input bound to the checked bytes."""
    pins = handoff.partition_pins(verifier)
    with TemporaryDirectory(prefix="euthymia-sft-") as directory:
        train = Path(directory) / "train.jsonl"
        validation = Path(directory) / "validation.jsonl"
        _copy_partition(handoff.train, train, pins["train"])
        _copy_partition(handoff.validation, validation, pins["validation"])

        config = _load_admitted_config(config_path, handoff.train, train)
        yield AdmittedSftInputs(config, validation)


def _load_admitted_config(
    config_path: Path, source: Path, snapshot: Path
) -> ExperimentConfig:
    from agoge_forger.config import load_config
    from yaml import YAMLError

    try:
        config = load_config(str(config_path))
    except (OSError, ValueError, TypeError, YAMLError):
        raise ValueError("Agoge could not load the SFT configuration") from None
    if Path(config.dataset_path) != source.resolve(strict=True):
        raise ValueError("Agoge dataset_path must select the admitted train partition")
    if config.dataset_text_field != "text":
        raise ValueError("Agoge dataset_text_field must select the admitted text")
    config.dataset_path = str(snapshot)
    return config


def _parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", type=Path, required=True)
    parser.add_argument("--verifier", default="euthymia-check-agoge-admission")
    for field in fields(SftHandoff):
        kind = str if field.name == "manifest_sha256" else Path
        parser.add_argument(
            "--" + field.name.replace("_", "-"), type=kind, required=True
        )
    return parser.parse_args()


def main() -> None:
    args = _parse_args()
    handoff = SftHandoff(
        **{field.name: getattr(args, field.name) for field in fields(SftHandoff)}
    )
    try:
        with admitted_sft_inputs(args.config, handoff, verifier=args.verifier):
            print(
                "Agoge loaded the SFT config with the admitted train and validation partitions."
            )
    except (ImportError, OSError, ValueError) as error:
        sys.exit(str(error))


if __name__ == "__main__":
    main()
