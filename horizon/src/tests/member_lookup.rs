use super::{GUEST, OWNER, area, entity_interaction_host::TestHost};
use crate::{
    Mod,
    model::{Flag, Member},
    service::Actor,
    store::Store,
};
use mod_api::{
    CommandArgument, CommandArgumentValue, CommandInvocation, CommandSource, DimensionKey,
    GameProfile, Hooks, PermissionLevel, PlayerLoggedInEvent, RunModCommandEvent, Text,
    prelude::PlayersHost,
};
use std::fs;
use uuid::Uuid;

const OLD_OWNER: Uuid = Uuid::from_u128(10);
const OLD_MEMBER: Uuid = Uuid::from_u128(11);

fn add(plugin: &Mod, host: &mut TestHost) -> Result<Vec<Text>, String> {
    let source = CommandSource::Player {
        player: host.player(OWNER.as_u128()).unwrap(),
        permission: PermissionLevel::All,
    };
    let command = CommandInvocation::new(
        vec!["pa".into(), "add".into()],
        vec![CommandArgument::new(
            "member".into(),
            CommandArgumentValue::Custom {
                kind: "purtmarsarea:completion_word".into(),
                value: "oFfLine".into(),
            },
        )],
        DimensionKey::OVERWORLD,
        [0.0, 64.0, 0.0],
    );
    crate::commands::run(
        plugin,
        host,
        &RunModCommandEvent {
            source: &source,
            command: &command,
            cancelled: false,
        },
    )
}

#[test]
fn offline_add_never_binds_other_claims_even_when_the_request_fails() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().into());
    let file = dir.path().join("areas.yml");
    let backup = dir.path().join("areas.yml.bak");
    let plugin = Mod::default();
    let before = {
        let mut service = plugin.service();
        service.start(dir.path().into());
        service.index.add(area(1, [0, 64, 0], 4)).unwrap();
        let mut unbound = area(OLD_OWNER.as_u128(), [16, 64, 0], 4);
        unbound.owner = None;
        unbound.owner_name = "Offline".into();
        service.index.add(unbound).unwrap();
        let mut other = area(OLD_MEMBER.as_u128(), [32, 64, 0], 4);
        other.members.insert(
            "offline".into(),
            Member {
                name: "Offline".into(),
                flags: [(Flag::Build, true)].into(),
            },
        );
        service.index.add(other).unwrap();
        service.save().unwrap();
        service.index.areas.clone()
    };
    let original = fs::read(&file).unwrap();
    let mut host = TestHost {
        position: [0.0, 64.0, 0.0],
        cached_profile: Some(GameProfile::new(GUEST.as_u128(), "Offline".into(), vec![])),
        ..Default::default()
    };
    host.fake.join(OWNER.as_u128(), 1).name = "Owner".into();
    assert_eq!(
        add(&plugin, &mut host).unwrap_err(),
        "玩家必须曾经加入此服务器"
    );
    host.played = Some(GUEST.as_u128());
    plugin
        .service()
        .config
        .as_mut()
        .unwrap()
        .settings
        .member_limit = 0;
    assert_eq!(add(&plugin, &mut host).unwrap_err(), "成员达到上限");
    assert_eq!(plugin.service().index.areas, before);
    assert_eq!(fs::read(&file).unwrap(), original);
    assert!(!backup.exists());
    assert!(!dir.path().join("known-players.yml").exists());
    plugin
        .service()
        .config
        .as_mut()
        .unwrap()
        .settings
        .member_limit = 1;
    assert_eq!(
        add(&plugin, &mut host).unwrap(),
        [crate::message("成员已更新")]
    );
    let saved = store.load().unwrap();
    assert_eq!(
        saved.areas[&OWNER].members[&GUEST.to_string()].name,
        "Offline"
    );
    for id in [OLD_OWNER, OLD_MEMBER] {
        assert_eq!(saved.areas[&id], before[&id]);
    }
    assert_eq!(fs::read(&backup).unwrap(), original);
    assert!(plugin.service().known_players.is_empty());
    let committed = fs::read(&file).unwrap();
    assert_eq!(
        add(&plugin, &mut host).unwrap_err(),
        "该玩家已是领地主人或成员"
    );
    assert_eq!(fs::read(&file).unwrap(), committed);
    assert_eq!(fs::read(backup).unwrap(), original);

    host.fake.join(GUEST.as_u128(), 2).name = "Offline".into();
    plugin.player_logged_in(
        &mut host,
        &mut PlayerLoggedInEvent {
            player: GUEST.as_u128(),
            name: "Offline",
        },
    );
    let bound = store.load().unwrap();
    assert_eq!(bound.areas[&OLD_OWNER].owner, Some(GUEST));
    assert!(!bound.areas[&OLD_MEMBER].members.contains_key("offline"));
    assert!(bound.areas[&OLD_MEMBER].members[&GUEST.to_string()].flags[&Flag::Build]);
    assert_eq!(bound.areas[&OWNER], saved.areas[&OWNER]);
}

#[test]
fn online_name_wins_without_rebinding_the_cache_and_import_binds_online_players_only() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = Mod::default();
    let mut service = plugin.service();
    service.start(dir.path().into());
    service.index.add(area(1, [0, 64, 0], 4)).unwrap();
    service.remember(OLD_MEMBER, "Offline").unwrap();
    let admin = Actor {
        uuid: OWNER,
        name: "Owner".into(),
        operator: false,
        named: Default::default(),
    };
    let mut host = TestHost::default();
    host.fake.join(GUEST.as_u128(), 2).name = "Offline".into();
    service.add_member(&host, OWNER, &admin, "OFFLINE").unwrap();
    assert_eq!(service.known_players["offline"].0, OLD_MEMBER);
    assert!(
        service.index.areas[&OWNER]
            .members
            .contains_key(&GUEST.to_string())
    );
    let legacy = dir.path().join("legacy-save");
    fs::create_dir(&legacy).unwrap();
    fs::write(
        legacy.join("world.yml"),
        "16,64,0: {owner: Offline, size: {x: 2, y: 2, z: 2}, members: {Other: {move: false}}}\n\
         32,64,0: {owner: Other, size: {x: 2, y: 2, z: 2}, members: {Offline: {move: true}}}\n",
    )
    .unwrap();
    assert_eq!(
        service.import_legacy(&[(GUEST, "Offline".into())]).unwrap(),
        2
    );
    let stored = Store::new(dir.path().into()).load().unwrap();
    let first = stored.at("world", [16, 64, 0]).unwrap();
    let second = stored.at("world", [32, 64, 0]).unwrap();
    assert_eq!(first.owner, Some(GUEST));
    assert!(first.members.contains_key("other"));
    assert_eq!(second.owner, None);
    assert!(second.members.contains_key(&GUEST.to_string()));
}
