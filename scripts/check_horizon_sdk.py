#!/usr/bin/env python3
"""Check the server plugin against a candidate Horizon SDK in a temporary copy."""

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from generate_horizon_defaults import PLUGIN, check as check_defaults


def build_env(checkout: Path) -> dict[str, str]:
    """Use the engine's compiler even when Homebrew precedes rustup on PATH."""
    if not (checkout / "crates/horizon-mod-api/Cargo.toml").is_file():
        raise ValueError(f"Missing Horizon Mod API in {checkout}")
    env = os.environ.copy()
    if env.get("CARGO_TARGET_DIR"):
        env["CARGO_TARGET_DIR"] = str(Path(env["CARGO_TARGET_DIR"]).resolve())
    version = (checkout / "tools/ci/rust-version").read_text().strip()
    env["RUSTUP_TOOLCHAIN"] = version
    if shutil.which("rustup"):
        root = subprocess.check_output(
            ["rustup", "run", version, "rustc", "--print", "sysroot"], text=True
        ).strip()
        env["PATH"] = str(Path(root) / "bin") + os.pathsep + env["PATH"]
    return env


def stage_plugin(work: Path, api: Path) -> None:
    check_defaults()
    for folder in ("src", "data"):
        shutil.copytree(PLUGIN / folder, work / folder)
    for name in ("Cargo.lock", "horizon-mod.toml"):
        shutil.copyfile(PLUGIN / name, work / name)
    manifest = (PLUGIN / "Cargo.toml").read_text()
    original = '".horizon/sdk/crates/horizon-mod-api"'
    if manifest.count(original) != 2:
        raise ValueError("Expected the normal and test dependencies to use the local Horizon SDK")
    (work / "Cargo.toml").write_text(
        manifest.replace(original, json.dumps(api.as_posix(), ensure_ascii=False))
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path, help="Horizon source root")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--test", action="store_true", help="run the host-side unit tests")
    mode.add_argument("--wasm", action="store_true", help="check the guest for wasm32-unknown-unknown")
    parser.add_argument("--locked", action="store_true", help="reject dependency changes")
    args = parser.parse_args()
    checkout = args.checkout.resolve()
    api = checkout / "crates/horizon-mod-api"
    cmd = ["cargo", "test"] if args.test else ["cargo", "check", "--tests"]
    if args.wasm:
        cmd = ["cargo", "check", "--lib", "--target", "wasm32-unknown-unknown"]
    if args.locked:
        cmd.append("--locked")
    cmd.append("--message-format=short")
    with tempfile.TemporaryDirectory(prefix="purtmarsarea-sdk-") as temp:
        work = Path(temp)
        try:
            env = build_env(checkout)
            stage_plugin(work, api)
        except (OSError, ValueError, subprocess.CalledProcessError) as error:
            parser.error(str(error))
        env["PURTMARSAREA_DATA_DIR"] = str(work / "test-data")
        print(f"SDK {api}\n{' '.join(cmd)}", file=sys.stderr, flush=True)
        missing = set()
        with subprocess.Popen(cmd, cwd=work, env=env, stderr=subprocess.PIPE, text=True) as proc:
            for line in proc.stderr:
                sys.stderr.write(line)
                match = re.search(r"error\[E0407\]: method `(\w+)` is not a member of trait `Hooks`", line)
                if match:
                    missing.add(match[1])
        if missing:
            print(f"Missing Hooks ({len(missing)}): {', '.join(sorted(missing))}", file=sys.stderr)
        return proc.returncode


if __name__ == "__main__":
    sys.exit(main())
