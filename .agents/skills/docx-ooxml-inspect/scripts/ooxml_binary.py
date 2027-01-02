"""Locate a runnable ooxml-typst, building only in this skill's own checkout."""

from __future__ import annotations

from collections.abc import Iterator
from functools import lru_cache
import json
import os
from pathlib import Path
import shutil
import subprocess


SKILL_DIR = Path(__file__).resolve().parents[1]
NAME = "ooxml-typst"
EXE = NAME + (".exe" if os.name == "nt" else "")


def _check(path: Path, command: str) -> Path:
    # Probe only the CLI, never the user's data. Old binaries lack 'effective'.
    try:
        proc = subprocess.run([str(path), command, "--help"], stdin=subprocess.DEVNULL,
                              capture_output=True, encoding="utf-8", errors="replace", timeout=5)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise RuntimeError(f"Cannot run {path}: {exc}") from exc
    if proc.returncode:
        raise RuntimeError(f"{path} does not support {command}: {proc.stderr.strip()}")
    return path


def _build(root: Path, cargo: str) -> Path:
    cmd = [cargo, "build", "--locked", "-p", NAME, "--bin", NAME,
           "--message-format=json-render-diagnostics"]
    proc = subprocess.run(cmd, cwd=root, stdin=subprocess.DEVNULL, capture_output=True,
                          encoding="utf-8", errors="replace")
    if proc.returncode:
        raise RuntimeError(f"cargo build failed ({proc.returncode}): {proc.stderr.strip()}")
    # Cargo config can put the executable outside target/debug.
    for line in proc.stdout.splitlines():
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            continue
        if (isinstance(message, dict) and message.get("reason") == "compiler-artifact"
                and message.get("target", {}).get("name") == NAME and message.get("executable")):
            return root / message["executable"]
    raise RuntimeError(f"cargo build did not report an executable for {NAME}")


def _local_binaries(root: Path, crate: Path, cargo: str | None) -> Iterator[Path]:
    target = root / (os.environ.get("CARGO_TARGET_DIR") or "target")
    paths = [target / profile / EXE for profile in ("debug", "release")]
    binaries = sorted(((p.stat().st_mtime_ns, p) for p in paths if p.is_file()), reverse=True)
    if binaries and cargo:
        sources = [root / "Cargo.toml", root / "Cargo.lock", crate / "Cargo.toml",
                   crate / "build.rs", *(crate / "src").rglob("*")]
        newest = max(p.stat().st_mtime_ns for p in sources if p.is_file())
        binaries = [(t, p) for t, p in binaries if t >= newest]
    for _, path in binaries:
        yield path
    if cargo:
        yield _build(root, cargo)


def _candidates() -> Iterator[Path]:
    root = SKILL_DIR.parent.parent.parent
    crate = root / "crates" / NAME
    if (SKILL_DIR == root / ".agents" / "skills" / "docx-ooxml-inspect"
            and (root / "Cargo.toml").is_file() and (crate / "Cargo.toml").is_file()):
        cargo = shutil.which("cargo")
        yield from _local_binaries(root, crate, cargo)
        if cargo:
            return
    installed = shutil.which(EXE)
    if installed:
        yield Path(installed).absolute()
    bundled = SKILL_DIR / "bin" / EXE
    if bundled.is_file():
        yield bundled


@lru_cache(maxsize=2)
def resolve_binary(*, effective: bool = False) -> Path:
    """Resolve once per command for repeated DOCX parts in the same process."""
    command = "effective" if effective else "xml2dsl"
    override = os.environ.get("OOXML_TYPST_BIN")
    if override:
        try:
            return _check(Path(override).expanduser().absolute(), command)
        except (OSError, RuntimeError) as exc:
            raise RuntimeError(f"Invalid OOXML_TYPST_BIN: {exc}") from exc

    errors = []
    try:
        for path in _candidates():
            try:
                return _check(path, command)
            except RuntimeError as exc:
                errors.append(str(exc))
    except OSError as exc:
        raise RuntimeError(f"Cannot locate or build {NAME}: {exc}") from exc
    details = "\n".join(errors)
    raise RuntimeError(f"No usable {NAME} for {command}. Install Cargo in a typst2word "
                       f"checkout or set OOXML_TYPST_BIN.\n{details}".rstrip())
