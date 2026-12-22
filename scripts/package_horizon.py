#!/usr/bin/env python3
"""Build and verify the PurtmarsArea server WASM package and its shared standard library."""

import argparse
from hashlib import sha256, sha512
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
from zipfile import BadZipFile, ZipFile

from check_horizon_sdk import PLUGIN, build_env, stage_plugin

NAME = "purtmarsarea.hmod"
STD = "horizon-wasm-std.wasm"
API = Path("../../crates/horizon-mod-api")
WASM_HEADER = b"\0asm\x01\0\0\0"


def verify(package: Path, checked: dict, manifest: dict, compiler: str) -> None:
    expected = {
        "kind": "mod",
        "api": manifest["api"],
        "side": "server",
        "version": manifest["version"],
        "id": "purtmarsarea",
        "sha256": sha256(package.read_bytes()).hexdigest(),
        "wasm": True,
    }
    report = checked.get("report", {})
    if not checked.get("ok") or any(report.get(k) != v for k, v in expected.items()):
        raise ValueError(f"Unexpected Horizon package report: {checked}")
    with ZipFile(package) as archive:
        files = {"Cargo.lock"}
        for folder in ("src", "data"):
            files.update(p.relative_to(PLUGIN).as_posix() for p in (PLUGIN / folder).rglob("*")
                         if p.is_file())
        entries = files | {"Cargo.toml", "horizon-mod.toml", "mod.wasm"}
        if sorted(archive.namelist()) != sorted(entries):
            raise ValueError("Unexpected WASM package entries")
        cargo = (PLUGIN / "Cargo.toml").read_text().replace(
            ".horizon/sdk/crates/horizon-mod-api", API.as_posix()
        )
        if tomllib.loads(archive.read("Cargo.toml").decode()) != tomllib.loads(cargo):
            raise ValueError("Packaged Cargo.toml differs from staged source")
        actual = tomllib.loads(archive.read("horizon-mod.toml").decode())
        wasm = actual.pop("wasm")
        if actual != manifest or wasm["toolchain"].split(" ")[0] != compiler:
            raise ValueError("Unexpected WASM manifest or Rust toolchain")
        module = archive.read("mod.wasm")
        if not module.startswith(WASM_HEADER) or sha512(module).hexdigest() != wasm["sha512"]:
            raise ValueError("WASM module digest mismatch")
        for name in sorted(files):
            content = (PLUGIN / name).read_bytes()
            if archive.read(name) != content:
                raise ValueError(f"Package differs from plugin source: {name}")
            if name.startswith("data/") and content not in module:
                raise ValueError(f"Default resource missing from mod.wasm: {name}")
    with package.with_name(STD).open("rb") as library:
        if library.read(len(WASM_HEADER)) != WASM_HEADER or not library.read(1):
            raise ValueError(f"Invalid {STD}")


def publish(product: Path, out: Path) -> Path:
    """Stage both files on the destination volume before replacing the previous pair."""
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out) as temp:
        pending = Path(temp)
        for name in (STD, NAME):
            shutil.copyfile(product / name, pending / name)
        previous = pending / "previous.wasm"
        if (out / STD).exists():
            shutil.copy2(out / STD, previous)
        (pending / STD).replace(out / STD)
        try:
            (pending / NAME).replace(out / NAME)
        except OSError:
            if previous.exists():
                previous.replace(out / STD)
            else:
                (out / STD).unlink()
            raise
    return out / NAME


def pack(checkout: Path) -> Path:
    manifest = tomllib.loads((PLUGIN / "horizon-mod.toml").read_text())
    cargo = tomllib.loads((PLUGIN / "Cargo.toml").read_text())["package"]
    if (manifest["side"] != "server" or manifest["id"] != "purtmarsarea"
            or manifest["version"] != cargo["version"] or "native" in manifest or "wasm" in manifest):
        raise ValueError("Expected the source manifest of the PurtmarsArea server WASM plugin")
    pin = cargo["metadata"]["horizon"]["sdk"]
    if not re.fullmatch("[0-9a-f]{40}", pin) or subprocess.run(
        ["git", "merge-base", "--is-ancestor", pin, "HEAD"], cwd=checkout
    ).returncode:
        raise ValueError(f"The Horizon checkout must contain SDK revision {pin}")

    env = build_env(checkout)
    target = Path(env.get("CARGO_TARGET_DIR", checkout / "target"))
    tool = target / "debug" / ("cargo-horizon-mod.exe" if os.name == "nt" else "cargo-horizon-mod")
    # The CLI discovers the local SDK only inside the checkout. It rewrites the
    # manifest and writes mod.wasm, so never run it in the tracked plugin tree.
    stage = checkout / "target"
    stage.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=stage, prefix="purtmarsarea-") as temp:
        work = Path(temp)
        stage_plugin(work, API)
        product = work / "target/horizon-mod"
        package = product / NAME
        subprocess.run(["cargo", "build", "--locked", "-p", "cargo-horizon-mod"],
                       cwd=checkout, env=env, check=True)
        subprocess.run([tool, "build", "--wasm"], cwd=work, env=env, check=True)
        checked = json.loads(subprocess.check_output(
            [tool, "check", package, "--json"], cwd=work, env=env, text=True
        ))
        subprocess.run([tool, "wasm-std", product / STD], cwd=work, env=env, check=True)
        verify(package, checked, manifest, env["RUSTUP_TOOLCHAIN"])
        result = publish(product, PLUGIN / "target/horizon-mod")
        print(json.dumps(checked, ensure_ascii=False))
        print(result.with_name(STD))
        return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path, help="PigeonMoe Horizon source checkout")
    args = parser.parse_args()
    try:
        print(pack(args.checkout.resolve()))
    except (ValueError, KeyError, OSError, BadZipFile, subprocess.CalledProcessError) as error:
        parser.error(str(error))
