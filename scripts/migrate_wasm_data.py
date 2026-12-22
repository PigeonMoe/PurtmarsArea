#!/usr/bin/env python3
"""Copy existing PurtmarsArea data to an unused Horizon 26.4.1 WASM data folder while offline."""

import argparse
import ctypes
import json
import os
from pathlib import Path
import re
import stat
import sys
import tempfile
from uuid import UUID

FILES = ("config.yml", "areas.yml", "areas.yml.bak", "known-players.yml")
DATA_FILE_MAX = 64 << 20  # Host::data_files()
PLUGIN = Path("horizon-mod-data/purtmarsarea")


def directory(path: Path) -> Path:
    """Check every path component without following user-provided links."""
    path = Path(os.path.abspath(path))
    # macOS exposes these system temporary folders through /private.
    if sys.platform == "darwin" and path.parts[1:2] in (("tmp",), ("var",)):
        path = Path("/private") / path.relative_to("/")
    for part in (*reversed(path.parents), path):
        if not stat.S_ISDIR(part.lstat().st_mode):
            raise ValueError(f"Expected a directory without symbolic links: {part}")
    return path


def regular(path: Path) -> os.stat_result:
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
        raise ValueError(f"Expected a regular file without links: {path}")
    return info


def read(path: Path) -> bytes:
    info = regular(path)
    if info.st_size > DATA_FILE_MAX:
        raise ValueError(f"File exceeds 64 MiB: {path}")
    flags = getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    with open(path, "rb", opener=lambda p, f: os.open(p, f | flags)) as stream:
        if not os.path.samestat(info, os.fstat(stream.fileno())):
            raise ValueError(f"File changed during migration: {path}")
        data = stream.read(DATA_FILE_MAX + 1)
        if len(data) != info.st_size or info.st_mtime_ns != os.fstat(stream.fileno()).st_mtime_ns:
            raise ValueError(f"File changed during migration: {path}")
        return data


def verified_players(instance: Path, world: Path) -> dict[str, list[str]]:
    """Mirror known_from_world_cache: bind only a valid name backed by a player save."""
    try:
        profiles = json.loads(read(instance / "usercache.json"))
    except FileNotFoundError:
        return {}
    if not isinstance(profiles, list):
        raise ValueError("Expected an array in usercache.json")
    folders = []
    for name in ("players/data", "playerdata"):
        try:
            folders.append(directory(world / name))
        except FileNotFoundError:
            pass
    known = {}
    for profile in profiles:
        if (not isinstance(profile, dict) or not isinstance(profile.get("name"), str)
                or not isinstance(profile.get("uuid"), str)):
            raise ValueError("Invalid player profile in usercache.json")
        name, uid = profile["name"], UUID(profile["uuid"])
        # UUID() also accepts misplaced hyphens and braces. Only bind names
        # from one of the four UUID encodings accepted by the Rust store.
        if profile["uuid"].lower() not in (uid.hex, str(uid), uid.urn, "{" + str(uid) + "}"):
            raise ValueError("Invalid player UUID in usercache.json")
        if not re.fullmatch("[A-Za-z0-9_]{1,16}", name):
            continue
        for folder in folders:
            try:
                regular(folder / f"{uid}.dat")
            except FileNotFoundError:
                continue
            known.setdefault(name.lower(), [str(uid), name])
            break
    return known


def legacy_files(source: Path):
    try:
        legacy = directory(source / "legacy-save")
    except FileNotFoundError:
        return
    for path in sorted(legacy.iterdir()):
        if path.suffix != ".yml":
            continue
        # Horizon's ConfigPath validates portable names on every platform.
        if (re.search(r'[\x00-\x1f\x7f-\x9f\\:<>"|?*]', path.name)
                or re.match(r"^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])\.", path.name, re.I | re.ASCII)):
            raise ValueError(f"Unsupported Horizon data file name: {path.name}")
        yield path


def publish(staged: Path, target: Path) -> None:
    # POSIX rename() can replace a concurrently created empty directory.
    # Ask the filesystem itself to enforce no-replace at the point of publication.
    if os.name == "nt":
        staged.rename(target)
        return
    libc = ctypes.CDLL(None, use_errno=True)
    src, dst = os.fsencode(staged), os.fsencode(target)
    if sys.platform == "darwin":
        result = libc.renamex_np(src, dst, 4)  # RENAME_EXCL
    elif sys.platform.startswith("linux") and hasattr(libc, "renameat2"):
        result = libc.renameat2(-100, src, -100, dst, 1)  # AT_FDCWD, RENAME_NOREPLACE
    else:
        raise OSError("This platform lacks an atomic no-replace directory rename")
    if result:
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code), target)


def migrate(instance: Path, source: Path | None = None, world: Path | None = None) -> Path:
    instance = directory(instance)
    source = directory(instance / (source or os.environ.get("PURTMARSAREA_DATA_DIR") or "plugins/PurtmarsArea"))
    target = instance / PLUGIN
    target.parent.mkdir(exist_ok=True)
    directory(target.parent)
    if os.path.lexists(target):
        raise FileExistsError(f"Refusing to overwrite {target}")
    with tempfile.TemporaryDirectory(prefix=".purtmarsarea-", dir=target.parent) as temp:
        staged = Path(temp) / target.name
        staged.mkdir(mode=0o700)
        for name in FILES:
            try:
                data = read(source / name)
            except FileNotFoundError:
                continue
            (staged / name).write_bytes(data)
        for path in legacy_files(source):
            (staged / "legacy-save").mkdir(exist_ok=True)
            (staged / "legacy-save" / path.name).write_bytes(read(path))
        if world is not None:
            known = verified_players(instance, directory(instance / world))
            data = (json.dumps(known, sort_keys=True) + "\n").encode()
            if len(data) > DATA_FILE_MAX:
                raise ValueError("verified-players.json exceeds Horizon's 64 MiB limit")
            (staged / "verified-players.json").write_bytes(data)
        if not any(staged.iterdir()):
            raise ValueError(f"No PurtmarsArea data found in {source}")
        publish(staged, target)
    return target


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("instance", type=Path, help="server instance directory")
    parser.add_argument("--source", type=Path, help="override PURTMARSAREA_DATA_DIR or plugins/PurtmarsArea")
    parser.add_argument("--world", type=Path, help="verify names in usercache.json against this world")
    parser.epilog = "Relative source and world paths are resolved under the instance directory."
    args = parser.parse_args()
    try:
        print(migrate(args.instance, args.source, args.world))
    except (ValueError, OSError) as error:
        parser.error(str(error))
