"""Prepare a reviewed Euthymia SFT handoff before loading an Agoge config."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import stat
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
class Handoff:
    manifest: Path
    manifest_sha256: str
    admitted: Path
    admission_report: Path
    rights_evidence: Path
    benchmark_membership: Path
    train: Path
    validation: Path

    @classmethod
    def from_args(cls, args: argparse.Namespace) -> Handoff:
        return cls(**{field.name: getattr(args, field.name) for field in fields(cls)})

    def verify(self, verifier: str | Path, extra: tuple[str, ...] = ()) -> bytes:
        command = [str(_verifier_executable(verifier)), *extra]
        for field in fields(self):
            option = field.name.replace("_", "-")
            command.append(f"--{option}={getattr(self, field.name)}")
        # The operator selects the executable independently of the handoff.
        # Each evidence value is a single --option=value argument, never shell input.
        result = subprocess.run(command, shell=False, capture_output=True, check=False)  # nosec B603  # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit.dangerous-subprocess-use-audit, python.lang.security.audit.dangerous-subprocess-use-tainted-env-args.dangerous-subprocess-use-tainted-env-args
        if result.returncode:
            diagnostic = result.stderr.decode("utf-8", errors="replace").rstrip()
            raise ValueError(diagnostic or "Euthymia admission failed")
        return result.stdout

    def partition_pins(
        self, verifier: str | Path, extra: tuple[str, ...] = ()
    ) -> dict[str, str]:
        return _partition_pins(
            self.verify(verifier, ("--print-partition-pins", *extra)),
            native=bool(extra),
        )


# Keep the SFT-only API introduced with the config gate.
SftHandoff = Handoff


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


def _is_sha256(value: object) -> bool:
    return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value) is not None


def _partition_pins(output: bytes, *, native: bool = False) -> dict[str, str]:
    try:
        pins = json.loads(output)
    except (UnicodeError, ValueError):
        raise ValueError("Verifier returned invalid partition pins JSON") from None
    roles = ("train", "validation", "held_out") if native else ("train", "validation")
    if not isinstance(pins, dict) or not all(
        _is_sha256(pins.get(key)) for key in roles
    ):
        raise ValueError(f"Verifier must return SHA-256 pins for {', '.join(roles)}")
    return {role: pins[role] for role in roles}


@dataclass(frozen=True)
class AdmittedSftInputs:
    """Both paths belong to the admission context and expire on exit."""

    config: ExperimentConfig
    validation_path: Path


@contextmanager
def _regular_reader(source: Path):
    flags = (
        os.O_RDONLY
        | getattr(os, "O_BINARY", 0)
        | getattr(os, "O_NONBLOCK", 0)
        | getattr(os, "O_NOFOLLOW", 0)
    )
    with os.fdopen(os.open(source, flags), "rb") as reader:
        if not stat.S_ISREG(os.fstat(reader.fileno()).st_mode):
            raise ValueError("Staging requires a regular file")
        yield reader


def copy_pinned_file(source: Path, target: Path, expected_digest: str) -> None:
    digest = hashlib.sha256()
    with _regular_reader(source) as reader, target.open("xb") as writer:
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
        copy_pinned_file(handoff.train, train, pins["train"])
        copy_pinned_file(handoff.validation, validation, pins["validation"])

        config = load_admitted_config(config_path, handoff.train, train)
        yield AdmittedSftInputs(config, validation)


def load_admitted_config(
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


def add_handoff_arguments(parser: argparse.ArgumentParser) -> None:
    for field in fields(Handoff):
        kind = str if field.name == "manifest_sha256" else Path
        parser.add_argument(
            "--" + field.name.replace("_", "-"), type=kind, required=True
        )


def _parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", type=Path, required=True)
    parser.add_argument("--verifier", default="euthymia-check-agoge-admission")
    add_handoff_arguments(parser)
    return parser.parse_args()


def main() -> None:
    args = _parse_args()
    handoff = SftHandoff.from_args(args)
    try:
        with admitted_sft_inputs(args.config, handoff, verifier=args.verifier):
            print(
                "Agoge loaded the SFT config with the admitted train and validation partitions."
            )
    except (ImportError, OSError, ValueError) as error:
        sys.exit(str(error))


if __name__ == "__main__":
    main()
