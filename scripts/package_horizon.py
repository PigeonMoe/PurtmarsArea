#!/usr/bin/env python3
"""Pack the pinned PurtmarsArea sources with Horizon's native package validator."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
from zipfile import ZipFile

from generate_horizon_defaults import check as check_defaults

PLUGIN = Path(__file__).resolve().parents[1] / "horizon"
NAME = "purtmarsarea.hmod"


def pack(checkout: Path, server_sdk: Path | None = None) -> Path:
    check_defaults()
    manifest = tomllib.loads((PLUGIN / "horizon-mod.toml").read_text())
    native = manifest["native"]
    commit = subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=checkout, text=True
    ).strip()
    if native["horizon"] != commit:
        raise ValueError(f"Expected Horizon {native['horizon']}, found {commit}")
    if manifest["side"] != "server" or manifest["id"] != "purtmarsarea":
        raise ValueError("Expected a server-side PurtmarsArea package")
    env = os.environ.copy()
    if server_sdk:
        if not server_sdk.is_dir():
            raise ValueError(f"Missing server SDK directory: {server_sdk}")
        sdk_identity = server_sdk / "horizon-prebuilt.json"
        identity = json.loads(sdk_identity.read_text())
        if identity.get("side") != "server" or identity.get("commit") != commit:
            raise ValueError(f"Expected a dedicated server SDK for {commit}")
        env["HORIZON_PREBUILT_SDK"] = str(server_sdk.resolve())
    # Keep the published SDK path intact. The checkout supplies the packaging tool
    # and the game tree context. A matching server SDK can also link the native code.
    subprocess.run(["cargo", "build", "--locked", "-p", "cargo-horizon-mod"], cwd=checkout, check=True)
    target = checkout / os.environ.get("CARGO_TARGET_DIR", "target")
    tool = target / "debug" / ("cargo-horizon-mod.exe" if os.name == "nt" else "cargo-horizon-mod")
    stage = checkout / "target"
    stage.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=stage, prefix="purtmarsarea-") as temp:
        work = Path(temp)
        for folder in ("src", "data"):
            shutil.copytree(PLUGIN / folder, work / folder)
        for name in ("Cargo.toml", "Cargo.lock", "horizon-mod.toml"):
            shutil.copyfile(PLUGIN / name, work / name)
        # game_tree() resolves the SDK dependency to the enclosing checkout.
        # The link is confined to this temporary project and excluded by the packer.
        sdk = work / ".horizon/sdk/api/crates/horizon-mod-api"
        sdk.parent.mkdir(parents=True)
        sdk.symlink_to(checkout / "crates/horizon-mod-api", target_is_directory=True)
        mode = "--server" if server_sdk else "--package-only"
        subprocess.run([tool, "build", mode], cwd=work, env=env, check=True)
        package = work / "target/horizon-mod" / NAME
        checked = json.loads(subprocess.check_output(
            [tool, "check", package, "--json"], cwd=work, text=True
        ))
        report = checked["report"]
        expected = {
            "kind": "native-mod",
            "game": native["game"],
            "api": f"native-1/{commit}/{native['mixins']}",
            "version": manifest["version"],
            "id": manifest["id"],
            "sha256": sha256(package.read_bytes()).hexdigest(),
            "wasm": False,
        }
        if not checked.get("ok") or any(report.get(k) != v for k, v in expected.items()):
            raise ValueError(f"Unexpected Horizon package report: {checked}")
        # No missing modules or accidentally bundled local SDK, credentials or build output.
        with ZipFile(package) as archive:
            files = {"Cargo.toml", "Cargo.lock", "horizon-mod.toml"}
            for folder in ("src", "data"):
                files.update(p.relative_to(PLUGIN).as_posix() for p in (PLUGIN / folder).rglob("*")
                             if p.is_file())
            if set(archive.namelist()) != files or len(archive.namelist()) != len(files):
                raise ValueError("Unexpected native source package entries")
            for name in files:
                if archive.read(name) != (PLUGIN / name).read_bytes():
                    raise ValueError(f"Package differs from plugin source: {name}")
        out = PLUGIN / "target/horizon-mod"
        out.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=out) as temp_out:
            pending = Path(temp_out) / NAME
            shutil.copyfile(package, pending)
            if server_sdk:
                build = package.parent / "native" / commit[:12] / "server"
                libraries = [p for p in build.iterdir()
                             if p.is_file() and p.suffix in (".dylib", ".dll", ".so")]
                if len(libraries) != 1 or not libraries[0].stat().st_size:
                    raise ValueError("Expected exactly one server library")
                library = libraries[0]
                destination = out / "native" / commit[:12] / "server"
                destination.mkdir(parents=True, exist_ok=True)
                copy = Path(temp_out) / library.name
                shutil.copy2(library, copy)
                proof = {
                    "horizon": commit, "target": identity["target"], "library": library.name,
                    "sdk_sha256": sha256(sdk_identity.read_bytes()).hexdigest(),
                    "package_sha256": expected["sha256"],
                    "library_sha256": sha256(copy.read_bytes()).hexdigest(),
                }
                record = Path(temp_out) / "build.json"
                record.write_text(json.dumps(proof, indent=2) + "\n")
                copy.replace(destination / library.name)
                record.replace(destination / "build.json")
                print(f"Verified server build: {destination / library.name}")
            pending.replace(out / NAME)
        print(json.dumps(checked, ensure_ascii=False))
        return out / NAME


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path, help="PigeonMoe Horizon source checkout")
    parser.add_argument("--server-sdk", type=Path, help="also link against an existing local server SDK")
    args = parser.parse_args()
    try:
        print(pack(args.checkout.resolve(), args.server_sdk))
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        parser.error(str(error))
