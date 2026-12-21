#!/usr/bin/env python3
"""Compile the native plugin against a candidate Horizon checkout in a temporary copy."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile


PLUGIN = Path(__file__).resolve().parents[1] / "horizon"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path, help="Horizon source root")
    parser.add_argument("--test", action="store_true", help="run unit tests after compilation")
    parser.add_argument("--locked", action="store_true", help="reject dependency changes")
    parser.add_argument("--sdk-26-4", action="store_true", help="check the 26.4 adapters")
    args = parser.parse_args()
    api = args.checkout.resolve() / "crates/horizon-mod-api"
    if not (api / "Cargo.toml").is_file():
        parser.error(f"Missing {api / 'Cargo.toml'}")

    cmd = ["cargo", "test"] if args.test else ["cargo", "check", "--tests"]
    if args.sdk_26_4:
        cmd.extend(["--features", "sdk-26-4"])
    if args.locked:
        cmd.append("--locked")
    cmd.append("--message-format=short")
    with tempfile.TemporaryDirectory(prefix="purtmarsarea-sdk-") as temp:
        work = Path(temp)
        for folder in ("src", "data"):
            shutil.copytree(PLUGIN / folder, work / folder)
        for name in ("Cargo.lock", "horizon-mod.toml"):
            shutil.copyfile(PLUGIN / name, work / name)
        manifest = (PLUGIN / "Cargo.toml").read_text()
        original = '".horizon/sdk/api/crates/horizon-mod-api"'
        if manifest.count(original) != 2:
            parser.error("Expected the normal and test dependencies to use the local Horizon SDK")
        (work / "Cargo.toml").write_text(
            manifest.replace(original, json.dumps(str(api), ensure_ascii=False))
        )
        env = os.environ.copy()
        if env.get("CARGO_TARGET_DIR"):
            env["CARGO_TARGET_DIR"] = str(Path(env["CARGO_TARGET_DIR"]).resolve())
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
