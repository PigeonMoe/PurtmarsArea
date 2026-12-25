use super::{GUEST, OWNER};
use crate::{
    model::Flag,
    service::{Actor, Service},
    store::{Store, parse},
};
use std::fs;

const WORLD: &str = "minecraft:overworld";
const CENTER: [i32; 3] = [-16, 64, 0];

fn snapshot(schema: u8) -> String {
    let bounds = match schema {
        2 => "rx: 8, ry: 8, rz: 8",
        3 => "min-x: -24, min-y: 56, min-z: -8, max-x: -8, max-y: 72, max-z: 8",
        _ => unreachable!(),
    };
    format!(
        "schema: {schema}
areas:
  {OWNER}:
    world: world
    owner-name: Owner
    volumes:
    - {{x: -16, y: 64, z: 0, {bounds}, core: 10}}
    flags: {{build: false}}
    members:
      {GUEST}:
        name: Guest
        flags: {{build: true}}
"
    )
}

fn check_recovery(invalid: &str, valid: &str) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("areas.yml");
    let backup = dir.path().join("areas.yml.bak");
    let actor = Actor {
        uuid: GUEST,
        name: "Guest".into(),
        operator: false,
        named: Default::default(),
    };
    fs::write(&path, valid).unwrap();
    fs::write(&backup, "previous backup").unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    assert!(service.allowed(&actor, WORLD, CENTER, Flag::Build));
    fs::write(&path, invalid).unwrap();
    assert!(service.reload(|_| Ok(())).is_err(), "{invalid}");
    assert!(!service.allowed(&actor, WORLD, CENTER, Flag::Build));
    assert!(service.save().is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
    assert_eq!(fs::read_to_string(&backup).unwrap(), "previous backup");
    fs::write(&path, valid).unwrap();
    service.reload(|_| Ok(())).unwrap();
    assert!(service.allowed(&actor, WORLD, CENTER, Flag::Build));
    service.save().unwrap();
    assert_eq!(fs::read_to_string(&backup).unwrap(), valid);
    assert_eq!(
        Store::new(dir.path().into()).load().unwrap().areas,
        service.index.areas
    );
}

#[test]
fn blank_or_null_member_names_lock_the_snapshot_until_repaired() {
    for schema in [2, 3] {
        let valid = snapshot(schema);
        for name in ["''", "'   '", "'　'", "null", "~", ""] {
            let bad = valid.replace("name: Guest", &format!("name: {name}"));
            check_recovery(&bad, &valid);
        }
        for field in ["world: world", "owner-name: Owner"] {
            let key = field.split_once(':').unwrap().0;
            assert!(parse(&valid.replace(field, &format!("{key}: null"))).is_err());
        }
        let quoted = valid.replace("name: Guest", "name: 'null'");
        assert_eq!(
            parse(&quoted).unwrap().areas[&OWNER].members[&GUEST.to_string()].name,
            "null"
        );
    }
}

#[test]
fn duplicate_area_ids_cannot_discard_an_earlier_claim() {
    for schema in [2, 3] {
        let id = "00000000-0000-0000-0000-00000000000a";
        let valid = snapshot(schema).replace(&OWNER.to_string(), id);
        for key in [id.to_string(), id.to_uppercase()] {
            let duplicate = format!(
                "{valid}  {key}:\n    world: another\n    owner-name: Other\n    volumes: {}\n",
                if schema == 2 {
                    "[{x: 1, y: 64, z: 2, rx: 1, ry: 1, rz: 1}]"
                } else {
                    "[{x: 1, y: 64, z: 2, min-x: 0, min-y: 63, min-z: 1, max-x: 2, max-y: 65, max-z: 3}]"
                }
            );
            assert!(parse(&duplicate).err().unwrap().contains(id));
            check_recovery(&duplicate, &valid);
        }
    }
}

#[test]
fn paper_schema_uses_bukkit_get_int_without_narrowing_to_a_byte() {
    for schema in [2, 3] {
        let data = snapshot(schema);
        let key = format!("schema: {schema}");
        let expected = parse(&data).unwrap().areas;
        for suffix in [".0", ".5"] {
            let yaml = data.replace(&key, &format!("{key}{suffix}"));
            assert_eq!(parse(&yaml).unwrap().areas, expected);
        }
        for bad in [format!("'{schema}'"), (256 + schema as i32).to_string()] {
            assert!(parse(&data.replace(&key, &format!("schema: {bad}"))).is_err());
        }
    }
}

#[test]
fn paper_volume_numbers_must_be_exact_integers_in_both_schemas() {
    for schema in [2, 3] {
        let valid = snapshot(schema);
        let expected = parse(&valid).unwrap().areas;
        let coords = valid.lines().find(|line| line.contains("{x:")).unwrap();
        for field in coords
            .split_once('{')
            .unwrap()
            .1
            .split(", ")
            .take_while(|f| !f.starts_with("core:"))
        {
            let (key, _) = field.split_once(':').unwrap();
            let same = valid.replace(field, &format!("{field}.0"));
            assert_eq!(parse(&same).unwrap().areas, expected, "{same}");
            for bad in [
                "1.5",
                "'1'",
                "true",
                "null",
                ".nan",
                ".inf",
                "2147483648",
                "-2147483649",
            ] {
                assert!(
                    parse(&valid.replace(field, &format!("{key}: {bad}"))).is_err(),
                    "{key}: {bad}"
                );
            }
        }
    }
}

#[test]
fn absent_and_null_core_keys_use_zero_without_rewriting_quoted_ids() {
    for schema in [2, 3] {
        let data = snapshot(schema);
        for (core, expected) in [
            ("", "0"),
            (", core: null", "0"),
            (", core: ~", "0"),
            (", core: 'null'", "null"),
            (", core: '007'", "007"),
            (", core: 10", "10"),
        ] {
            let index = parse(&data.replace(", core: 10", core)).unwrap();
            assert_eq!(index.areas[&OWNER].volumes[0].core, expected);
        }
    }
}

#[test]
fn nested_yaml_defaults_preserve_first_source_and_explicit_overrides_on_save() {
    for schema in [2, 3] {
        let data = snapshot(schema)
            .replace("areas:", "base: &base {welcome: First, farewell: Inherited, flags: {build: false, pvp: false}}
parent: &parent {<<: *base, name: '007'}
other: &other {welcome: Last, flags: {build: true}}
member: &member {name: 'false', flags: {build: true}}
areas:")
            .replace("    flags: {build: false}", "    <<: [*parent, *other]\n    farewell: Local")
            .replace("        name: Guest\n        flags: {build: true}", "        <<: *member");
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into());
        fs::write(dir.path().join("areas.yml"), &data).unwrap();
        let index = store.load().unwrap();
        let claim = &index.areas[&OWNER];
        assert_eq!(claim.welcome, "First");
        assert_eq!(claim.farewell, "Local");
        assert_eq!(claim.name, "007");
        assert_eq!(claim.volumes[0].core, "10");
        assert!(!claim.enabled(Flag::Pvp, true));
        assert!(!claim.enabled(Flag::Build, true));
        assert!(claim.allows(Flag::Build, GUEST, "Guest", false));
        assert_eq!(claim.members[&GUEST.to_string()].name, "false");
        store.save(&index).unwrap();
        assert_eq!(store.load().unwrap().areas, index.areas);
        assert_eq!(
            fs::read_to_string(dir.path().join("areas.yml.bak")).unwrap(),
            data
        );
        check_recovery(
            &data.replace("<<: [*parent, *other]", "<<: 42"),
            &snapshot(schema),
        );
    }
}

#[test]
fn only_plain_merge_keys_can_supply_permissions() {
    for schema in [2, 3] {
        let data = snapshot(schema)
            .replace(
                "areas:",
                "defaults: &defaults {welcome: '<<', farewell: 'use <<: here'}\nareas:",
            )
            .replace("    world: world", "    <<: *defaults\n    world: world");
        for key in ["'<<'", "\"<<\"", "\"\\x3c\\x3c\"", "!!str <<"] {
            let invalid = data.replace(
                "flags: {build: false}",
                &format!("flags: {{{key}: {{build: true}}}}"),
            );
            assert!(parse(&invalid).is_err(), "{key}");
        }
        let valid = data.replace("flags: {build: false}", "flags: {<<: {build: false}}");
        let index = parse(&valid).unwrap();
        let area = &index.areas[&OWNER];
        assert_eq!(area.welcome, "<<");
        assert_eq!(area.farewell, "use <<: here");
        assert!(!area.flags[&Flag::Build]);
    }
}

#[test]
fn invalid_legacy_names_cannot_create_an_unreadable_snapshot() {
    for (file, name) in [
        ("world.yml", "   "),
        ("world.yml", "　"),
        ("   .yml", "Guest"),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let valid = snapshot(3);
        let main = dir.join("areas.yml");
        let backup = dir.join("areas.yml.bak");
        fs::write(&main, &valid).unwrap();
        fs::write(&backup, "prior backup").unwrap();
        let mut service = Service::default();
        service.start(dir.into());
        let before = service.index.areas.clone();
        fs::create_dir(dir.join("legacy-save")).unwrap();
        let path = dir.join("legacy-save").join(file);
        let archive = format!(
            "40,64,0:\n  owner: Alice\n  size: {{x: 3, y: 3, z: 3}}\n  members:\n    '{name}': {{build: true}}\n"
        );
        fs::write(&path, &archive).unwrap();
        assert!(service.import_legacy(&[]).is_err(), "{file}: {name:?}");
        assert_eq!(service.index.areas, before);
        assert_eq!(fs::read_to_string(&path).unwrap(), archive);
        assert_eq!(fs::read_to_string(&main).unwrap(), valid);
        assert_eq!(fs::read_to_string(&backup).unwrap(), "prior backup");
        service.reload(|_| Ok(())).unwrap();
        assert_eq!(service.index.areas, before);
    }
}

#[test]
fn old_legacy_size_uses_bukkit_int_conversion_without_modifying_the_archive() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut service = Service::default();
    service.start(dir.into());
    fs::create_dir(dir.join("legacy-save")).unwrap();
    let file = dir.join("legacy-save/world.yml");
    let data = "0,64,0: {owner: Alice, size: {x: 3.9, y: 3.0, z: 3}, index: '10'}\n";
    fs::write(&file, data).unwrap();
    assert_eq!(service.import_legacy(&[]).unwrap(), 1);
    service.reload(|_| Ok(())).unwrap();
    let volume = &service.index.areas.values().next().unwrap().volumes[0];
    assert_eq!(volume.min, [-3, 61, -3]);
    assert_eq!(volume.max, [3, 67, 3]);
    assert_eq!(volume.core, "0");
    assert_eq!(fs::read_to_string(file).unwrap(), data);
}
