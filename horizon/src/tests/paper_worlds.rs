use super::{GUEST, OWNER, area, entity_interaction_host::TestHost, named_policy};
use crate::{
    model::{AreaIndex, Flag},
    permissions,
    service::{Actor, Service},
    store::{Store, parse},
};
use mod_api::{prelude::PlayersHost, testing::FakeHost};
use std::{fs, path::Path};

const OVERWORLD: &str = "minecraft:overworld";
const NETHER: &str = "minecraft:the_nether";
const END: &str = "minecraft:the_end";
const CORE: [i32; 3] = [0, 64, 0];
const OUTSIDE: [i32; 3] = [32, 64, 0];

fn guest() -> Actor {
    Actor {
        uuid: GUEST,
        name: "Guest".into(),
        operator: false,
        named: Default::default(),
    }
}

fn config(dir: &Path, settings: &str) {
    fs::write(
        dir.join("config.yml"),
        format!("Settings:\n{settings}\nCores:\n  '0': {{dimensions: {{x: 8, y: 8, z: 8}}}}\n"),
    )
    .unwrap();
}

fn claims(dir: &Path, worlds: &[&str]) -> Vec<u8> {
    let mut index = AreaIndex::default();
    for (n, world) in worlds.iter().enumerate() {
        let mut claim = area(1 + n as u128, CORE, 8);
        claim.world = (*world).to_owned();
        index.add(claim).unwrap();
    }
    Store::new(dir.into()).save(&index).unwrap();
    fs::read(dir.join("areas.yml")).unwrap()
}

#[test]
fn partial_aliases_keep_unrelated_paper_worlds_and_their_rules_after_reload() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let saved = claims(dir, &["world", "My.. Nether", "world_the_end"]);
    let mut service = Service::default();
    service.start(dir.into());
    config(
        dir,
        "  WorldAliases: {'minecraft:the_nether': 'My.. Nether'}\n  ClaimWorld: {world: [item-pick]}",
    );
    service.reload(|_| Ok(())).unwrap();
    for (id, name) in [
        (OVERWORLD, "world"),
        (NETHER, "My.. Nether"),
        (END, "world_the_end"),
    ] {
        assert_eq!(service.core(id, CORE).unwrap().world, name);
        assert!(!service.allowed(&guest(), id, CORE, Flag::Build));
    }
    assert!(!service.allowed(&guest(), OVERWORLD, OUTSIDE, Flag::Pick));
    assert!(service.allowed(&guest(), NETHER, OUTSIDE, Flag::Pick));
    assert_eq!(
        service
            .validate_create(&guest(), OVERWORLD, OUTSIDE, "0", 0..256)
            .unwrap()
            .world,
        "world"
    );
    assert_eq!(service.world("pack:sky/islands"), "pack:sky/islands");
    assert_eq!(fs::read(dir.join("areas.yml")).unwrap(), saved);
    assert!(!dir.join("areas.yml.bak").exists());
}

#[test]
fn raw_dimension_claims_survive_partial_aliases_and_reject_conflicting_imports() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let saved = claims(dir, &[OVERWORLD]);
    config(dir, "  WorldAliases: {'minecraft:the_nether': Another}");
    let mut service = Service::default();
    service.start(dir.into());
    assert_eq!(service.core(OVERWORLD, CORE).unwrap().world, OVERWORLD);
    assert!(!service.allowed(&guest(), OVERWORLD, CORE, Flag::Build));
    assert!(
        service
            .validate_create(&guest(), OVERWORLD, OUTSIDE, "0", 0..256)
            .is_err()
    );
    fs::create_dir(dir.join("legacy-save")).unwrap();
    fs::write(
        dir.join("legacy-save/world.yml"),
        "20,64,0: {owner: Owner, size: {x: 1, y: 1, z: 1}}\n",
    )
    .unwrap();
    assert!(
        service
            .import_legacy(&[])
            .unwrap_err()
            .contains("WorldAliases")
    );
    assert_eq!(service.index.areas.len(), 1);
    assert_eq!(fs::read(dir.join("areas.yml")).unwrap(), saved);
    assert!(!dir.join("areas.yml.bak").exists());
}

#[test]
fn omitted_world_uses_existing_literal_policy_and_does_not_share_another_world() {
    let dir = tempfile::tempdir().unwrap();
    config(
        dir.path(),
        &format!(
            "  WorldAliases: {{'pack:island': world}}\n  ClaimWorld: {{'{END}': [build]}}\n  PermissionNodes:\n    '{GUEST}':\n      'PurtmarsArea.bypass.{NETHER}': false"
        ),
    );
    let mut service = Service::default();
    service.start(dir.path().into());
    assert_eq!(service.world("pack:island"), "world");
    assert_eq!(service.world(OVERWORLD), OVERWORLD);
    assert_eq!(service.world(NETHER), NETHER);
    assert!(!service.allowed(&guest(), END, OUTSIDE, Flag::Build));
    let mut operator = guest();
    operator.operator = true;
    assert!(
        service
            .validate_create(&operator, NETHER, CORE, "0", 0..256)
            .is_err()
    );
}

#[test]
fn ambiguous_archives_lock_until_explicit_mapping_and_keep_both_originals() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let saved = claims(dir, &[OVERWORLD, "world"]);
    config(dir, "  WorldAliases: {}");
    let mut service = Service::default();
    service.start(dir.into());
    assert!(service.error.as_deref().unwrap().contains("WorldAliases"));
    assert!(!service.allowed(&guest(), OVERWORLD, OUTSIDE, Flag::Build));
    assert!(service.save().is_err());
    for name in [OVERWORLD, "world"] {
        config(dir, &format!("  WorldAliases: {{'{OVERWORLD}': '{name}'}}"));
        service.reload(|_| Ok(())).unwrap();
        assert_eq!(service.core(OVERWORLD, CORE).unwrap().world, name);
        assert_eq!(service.index.areas.len(), 2);
    }
    assert_eq!(fs::read(dir.join("areas.yml")).unwrap(), saved);
}

#[test]
fn named_creation_permission_handles_spaces_without_granting_a_global_bypass() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    config(
        dir.path(),
        &format!(
            "  WorldAliases: {{'{NETHER}': 'My.. Nether'}}\n  PermissionNodes:\n    '{GUEST}':\n      'PurtmarsArea.bypass.My.. Nether': true"
        ),
    );
    let plugin = crate::Mod::default();
    plugin.service().start(dir.path().into());
    let mut host = TestHost {
        fake: FakeHost::new(),
        ..Default::default()
    };
    host.fake.join(GUEST.as_u128(), 12).name = "Guest".into();
    let player = host.player(GUEST.as_u128()).unwrap();
    named_policy::attach(&mut host, &plugin, None);
    let actor = permissions::creation_actor(&plugin, &host, player, NETHER).unwrap();
    assert_eq!(actor.named.world, Some(("My.. Nether".into(), true)));
    assert!(
        plugin
            .service()
            .validate_create(&actor, NETHER, CORE, "0", 0..256)
            .is_ok()
    );
    assert!(
        plugin
            .service()
            .validate_create(&actor, END, CORE, "0", 0..256)
            .is_err()
    );
    let actor = permissions::bypass_actor(&plugin, &host, player).unwrap();
    assert_eq!(actor.named.bypass, Some(false));
    named_policy::attach(&mut host, &plugin, Some("test.policy"));
    let actor = permissions::creation_actor(&plugin, &host, player, NETHER).unwrap();
    assert!(
        plugin
            .service()
            .validate_create(&actor, NETHER, CORE, "0", 0..256)
            .is_err()
    );
}

#[test]
fn mixed_case_paper_flags_preserve_file_order_and_strict_values() {
    for (schema, bounds) in [
        (2, "rx: 1, ry: 1, rz: 1"),
        (
            3,
            "min-x: 0, min-y: 64, min-z: 0, max-x: 1, max-y: 65, max-z: 1",
        ),
    ] {
        let data = format!(
            "schema: {schema}
areas:
  {OWNER}:
    world: world
    owner-name: Owner
    volumes:
    - {{x: 0, y: 64, z: 0, {bounds}}}
    flags: {{build: true, BUILD: false, PvP: false}}
    members:
      {GUEST}:
        name: Guest
        flags: {{BuIlD: true}}
"
        );
        let index = parse(&data).unwrap();
        let claim = &index.areas[&OWNER];
        assert!(!claim.enabled(Flag::Build, true));
        assert!(!claim.enabled(Flag::Pvp, true));
        assert!(claim.allows(Flag::Build, GUEST, "Guest", false));
        assert!(parse(&data.replace("PvP", "unknown")).is_err());
        assert!(parse(&data.replace("BuIlD: true", "BuIlD: 'true'")).is_err());
    }
}

#[test]
fn legacy_import_reads_mixed_case_member_flags_without_modifying_source() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let mut service = Service::default();
    service.start(dir.into());
    fs::create_dir(dir.join("legacy-save")).unwrap();
    let file = dir.join("legacy-save/world.yml");
    let data = "0,64,0: {owner: Owner, size: {x: 1, y: 1, z: 1}, flags: {PVP: false}, members: {Guest: {ConTainer: true}}}\n";
    fs::write(&file, data).unwrap();
    service.import_legacy(&[]).unwrap();
    service.reload(|_| Ok(())).unwrap();
    assert!(!service.natural(OVERWORLD, CORE, Flag::Pvp));
    assert!(service.allowed(&guest(), OVERWORLD, CORE, Flag::Container));
    assert_eq!(fs::read_to_string(file).unwrap(), data);
}
