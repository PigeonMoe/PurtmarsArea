"""Offline fixtures for migrating the native plugin's files to the WASM data root."""

import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from uuid import UUID

import migrate_wasm_data as migration


class Migration(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.instance = Path(temp.name).resolve()
        self.source = self.instance / "plugins/PurtmarsArea"
        self.source.mkdir(parents=True)
        self.target = self.instance / migration.PLUGIN
        self.cache = self.instance / "usercache.json"
        self.world = self.instance / "world"
        self.world.mkdir()
        env = patch.dict(os.environ)
        env.start()
        self.addCleanup(env.stop)
        os.environ.pop("PURTMARSAREA_DATA_DIR", None)
        (self.source / "config.yml").write_bytes(b"Settings: {}\r\n")

    def test_yaml_and_legacy_bytes_preserved(self):
        for name in ("areas.yml", "areas.yml.bak", "known-players.yml"):
            (self.source / name).write_text(f"# {name}\nschema: 2\n")
        legacy = self.source / "legacy-save"
        legacy.mkdir()
        (legacy / "测试世界.yml").write_text("0,64,0: { owner: Owner }\n")
        (legacy / "ignore.txt").write_text("leave here")
        (self.source / "server.properties").write_text("unrelated")
        files = {name: (self.source / name).read_bytes()
                 for name in (*migration.FILES, "legacy-save/测试世界.yml")}
        self.assertEqual(migration.migrate(self.instance), self.target)
        self.assertEqual({p.relative_to(self.target).as_posix(): p.read_bytes()
                          for p in self.target.rglob("*") if p.is_file()}, files)
        for name, content in files.items():
            self.assertEqual((self.source / name).read_bytes(), content)
        with self.assertRaises(FileExistsError):
            migration.migrate(self.instance)

    def test_verified_names_require_matching_uuid_and_preserve_saved_identities(self):
        first, second, absent = (str(UUID(int=n)) for n in range(1, 4))
        for folder, uid in (("players/data", first), ("playerdata", second)):
            (self.world / folder).mkdir(parents=True)
            (self.world / folder / f"{uid}.dat").touch()
        profiles = [
            ("Owner", first), ("OWNER", second), ("Guest_1", second),
            ("NeverJoined", absent), ("Alias", second), ("", first),
            ("invalid-name", first), ("a" * 17, first), ("非英文", first),
        ]
        self.cache.write_text(json.dumps([{"name": n, "uuid": u} for n, u in profiles]))
        known = f"owner: ['{absent}', Owner]\n"
        (self.source / "known-players.yml").write_text(known)
        migration.migrate(self.instance, world=Path("world"))
        self.assertEqual((self.target / "known-players.yml").read_text(), known)
        self.assertEqual(json.loads((self.target / "verified-players.json").read_text()), {
            "owner": [first, "Owner"], "guest_1": [second, "Guest_1"], "alias": [second, "Alias"],
        })

    def test_custom_source_precedes_environment(self):
        os.environ["PURTMARSAREA_DATA_DIR"] = "not-the-real-folder"
        migration.migrate(self.instance, self.source, self.world)
        self.assertEqual(json.loads((self.target / "verified-players.json").read_text()), {})

    def test_environment_relative_to_instance(self):
        os.environ["PURTMARSAREA_DATA_DIR"] = "custom"
        self.source.rename(self.instance / "custom")
        migration.migrate(self.instance)
        self.assertTrue((self.target / "config.yml").is_file())

    def test_incomplete_or_invalid_profile_aborts_all_files(self):
        malformed = json.dumps([{"name": "Alice", "uuid": "-" + UUID(int=1).hex}])
        for text in ("[", "{}", "[{}]", '[{"uuid":"bad","name":"Someone"}]', malformed):
            with self.subTest(text=text), self.assertRaises(ValueError):
                self.cache.write_text(text)
                migration.migrate(self.instance, world=self.world)
            self.assertEqual(list(self.target.parent.iterdir()), [])

    def test_symlinks_in_source_or_destination_are_refused(self):
        other = self.instance / "other"
        other.mkdir()
        for path in (self.source / "areas.yml", self.source / "legacy-save", self.cache,
                     self.target.parent, self.target):
            with self.subTest(path=path):
                path.parent.mkdir(parents=True, exist_ok=True)
                if path.is_dir():
                    path.rmdir()
                path.symlink_to(other, target_is_directory=True)
                with self.assertRaises((OSError, ValueError)):
                    migration.migrate(self.instance, world=self.world)
                self.assertTrue(path.is_symlink())
                path.unlink()
                self.assertEqual(list(other.iterdir()), [])
        alias = self.instance / "alias"
        alias.symlink_to(self.source.parent, target_is_directory=True)
        with self.assertRaises(ValueError):
            migration.migrate(self.instance, alias / self.source.name)

    def test_linked_player_file_never_verifies_a_name(self):
        uid = str(UUID(int=5))
        folder = self.world / "playerdata"
        folder.mkdir()
        self.cache.write_text(json.dumps([{"name": "Player", "uuid": uid}]))
        (folder / f"{uid}.dat").symlink_to(self.source / "config.yml")
        with self.assertRaises(ValueError):
            migration.migrate(self.instance, world=self.world)
        self.assertFalse(self.target.exists())

    def test_rejects_abnormal_entries_without_partial_destination(self):
        legacy = self.source / "legacy-save"
        legacy.mkdir()
        for name in ("CON.yml", "bad:name.yml", "file.yml"):
            path = legacy / name
            with self.subTest(name=name), self.assertRaises(ValueError):
                if name == "file.yml":
                    path.mkdir()
                else:
                    path.touch()
                migration.migrate(self.instance)
            if path.is_dir():
                path.rmdir()
            else:
                path.unlink()
            self.assertFalse(self.target.exists())
        link = self.source / "areas.yml"
        link.hardlink_to(self.source / "config.yml")
        with self.assertRaises(ValueError):
            migration.migrate(self.instance)
        link.unlink()
        if hasattr(os, "mkfifo"):
            os.mkfifo(link)
            with self.assertRaises(ValueError):
                migration.migrate(self.instance)
            link.unlink()
        with patch.object(migration, "DATA_FILE_MAX", 1), self.assertRaises(ValueError):
            migration.migrate(self.instance)
        self.assertFalse(self.target.exists())

    def test_publish_refuses_even_a_concurrently_created_empty_directory(self):
        pending = self.instance / "pending"
        pending.mkdir()
        self.target.mkdir(parents=True)
        with self.assertRaises(FileExistsError):
            migration.publish(pending, self.target)
        self.assertTrue(pending.is_dir())
        self.assertEqual(list(self.target.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
