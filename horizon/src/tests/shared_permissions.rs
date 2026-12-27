use super::{GUEST, OWNER, area, entity_interaction_host::TestHost};
use crate::{
    Mod,
    model::{Flag, Member},
};
use mod_api::{
    DamagePlayer, DeviceBreakPreEvent, DevicePlacementPreEvent, EntityItemPlacePreEvent, Flow,
    Hooks, PermissionError, PermissionRead, PermissionValue, PlayerHarmfulPotionTargetEvent,
    PlayerLeashChangePreEvent, VehicleDamagePreEvent, testing::FakeHost,
};

const WORLD: &str = "minecraft:overworld";
const INSIDE: [f64; 3] = [1.5, 64., 0.5];

fn answer(builtin: bool, grant: bool) -> Result<PermissionRead, PermissionError> {
    Ok(PermissionRead {
        value: PermissionValue::Boolean(grant),
        builtin,
    })
}

fn claim(path: &std::path::Path) -> Mod {
    let plugin = Mod::default();
    let mut service = plugin.service();
    service.start(path.into());
    let mut claim = area(1, [0, 64, 0], 8);
    for flag in [
        Flag::Build,
        Flag::Leash,
        Flag::DamageAnimals,
        Flag::DamageMonster,
        Flag::Pvp,
    ] {
        claim.flags.insert(flag, false);
    }
    service.index.add(claim).unwrap();
    drop(service);
    plugin
}

#[test]
fn read_only_player_hooks_recheck_grants_revocations_and_failed_policies() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = claim(dir.path());
    let mut host = TestHost {
        fake: FakeHost::new(),
        ..Default::default()
    };
    let player = GUEST.as_u128();
    host.fake.join(player, 22).name = "Guest".into();
    let attacker = DamagePlayer {
        uuid: player,
        name: "Guest".into(),
        permission: 4,
        dimension: WORLD.into(),
        position: [12., 64., 0.],
    };
    let mut place = EntityItemPlacePreEvent {
        player,
        dimension: WORLD,
        position: INSIDE,
        kind: "minecraft:oak_boat",
        cancelled: false,
    };
    let mut leash = PlayerLeashChangePreEvent {
        player,
        entity: 23,
        dimension: WORLD,
        position: INSIDE,
        attach: true,
        cancelled: false,
    };
    let mut potion = PlayerHarmfulPotionTargetEvent {
        player,
        dimension: WORLD,
        position: INSIDE,
        target: 23,
        target_kind: "minecraft:pig",
        cancelled: false,
    };
    let mut damage = VehicleDamagePreEvent {
        vehicle: 24,
        kind: "minecraft:oak_boat",
        dimension: WORLD,
        position: INSIDE,
        player: Some(&attacker),
        cancelled: false,
    };
    for (local, policy, expected) in [
        (false, answer(true, true), Flow::Cancel),
        (false, answer(false, true), Flow::Continue),
        (true, answer(false, false), Flow::Cancel),
        (true, Err(PermissionError::HandlerFailed), Flow::Cancel),
        (true, answer(true, false), Flow::Continue),
    ] {
        plugin
            .service()
            .config
            .as_mut()
            .unwrap()
            .settings
            .permission_nodes
            .insert(GUEST, [("PurtmarsArea.bypass".into(), local)].into());
        host.shared_answer = Some((player, policy));
        assert_eq!(plugin.entity_item_place_pre(&host, &mut place), expected);
        for attach in [true, false] {
            leash.attach = attach;
            assert_eq!(plugin.player_leash_change_pre(&host, &mut leash), expected);
        }
        for target in ["minecraft:pig", "minecraft:zombie"] {
            potion.target_kind = target;
            assert_eq!(
                plugin.player_harmful_potion_target(&host, &mut potion),
                expected
            );
        }
        assert_eq!(plugin.vehicle_damage_pre(&host, &mut damage), expected);
    }
    // Neither the PVP veto nor environmental vehicle damage asks about bypass.
    host.shared_answer = Some((OWNER.as_u128(), answer(false, true)));
    potion.target_kind = "minecraft:player";
    assert_eq!(
        plugin.player_harmful_potion_target(&host, &mut potion),
        Flow::Cancel
    );
    damage.player = None;
    assert_eq!(plugin.vehicle_damage_pre(&host, &mut damage), Flow::Cancel);
}

#[test]
fn offline_devices_resolve_the_saved_owner_without_losing_name_membership_or_core_protection() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = claim(dir.path());
    let mut host = TestHost {
        fake: FakeHost::new(),
        ..Default::default()
    };
    let owner = GUEST.as_u128();
    let check = |host: &TestHost, operator, pos, expected| {
        let mut place = DevicePlacementPreEvent {
            owner,
            operator,
            dimension: WORLD,
            pos,
            cancelled: false,
        };
        let mut remove = DeviceBreakPreEvent {
            owner,
            operator,
            dimension: WORLD,
            pos,
            cancelled: false,
        };
        assert_eq!(plugin.device_placement_pre(host, &mut place), expected);
        assert_eq!(plugin.device_break_pre(host, &mut remove), expected);
    };
    let pos = [1, 64, 0];
    host.shared_answer = Some((owner, answer(true, false)));
    check(&host, true, pos, Flow::Continue);
    check(&host, false, pos, Flow::Cancel);
    host.shared_answer = Some((owner, answer(false, true)));
    check(&host, false, pos, Flow::Continue);
    check(&host, false, [0, 64, 0], Flow::Cancel);
    host.shared_answer = Some((owner, answer(false, false)));
    check(&host, true, pos, Flow::Cancel);
    host.shared_answer = Some((owner, Err(PermissionError::HandlerFailed)));
    check(&host, true, pos, Flow::Cancel);
    // For an online owner the built-in policy has the current level. The
    // device event's operator bit is only the fallback for an offline owner.
    let mut online = TestHost {
        fake: FakeHost::new(),
        ..Default::default()
    };
    online.fake.join(owner, 22).name = "Guest".into();
    online.shared_answer = Some((owner, answer(true, true)));
    check(&online, false, pos, Flow::Continue);
    online.shared_answer = Some((owner, answer(true, false)));
    check(&online, true, pos, Flow::Cancel);
    {
        let mut service = plugin.service();
        service.remember(GUEST, "Guest").unwrap();
        service.index.areas.get_mut(&OWNER).unwrap().members.insert(
            "guest".into(),
            Member {
                name: "Guest".into(),
                flags: [(Flag::Build, true)].into(),
            },
        );
    }
    check(&host, false, pos, Flow::Continue);
}

#[test]
fn a_missing_level_answer_cannot_restore_static_or_operator_bypass() {
    use mod_api::{BlockGrowthCandidatePreEvent, BlockPos, LevelDimension, LevelHost};
    struct Level(Option<Result<PermissionRead, PermissionError>>);
    impl LevelHost for Level {
        fn permission_query_snapshot(
            &self,
            node: &mod_api::PermissionNode,
            uuid: u128,
        ) -> Result<PermissionRead, PermissionError> {
            assert_eq!(node, &crate::permissions::bypass_node());
            assert_eq!(uuid, GUEST.as_u128());
            self.0
                .clone()
                .expect("no player permission on natural growth")
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let plugin = claim(dir.path());
    let pos = BlockPos::new(1, 64, 0);
    let mut event = BlockGrowthCandidatePreEvent {
        dimension: LevelDimension::Overworld,
        origin: pos,
        pos,
        structure: false,
        fertilized: true,
        player: Some(GUEST.as_u128()),
        name: "Guest",
        permission_level: 4,
        cancelled: false,
    };
    plugin
        .service()
        .config
        .as_mut()
        .unwrap()
        .settings
        .permission_nodes
        .insert(GUEST, [("PurtmarsArea.bypass".into(), true)].into());
    let test = |read, event: &mut BlockGrowthCandidatePreEvent<'_>| {
        plugin.block_growth_candidate_pre(&Level(Some(read)), event)
    };
    assert_eq!(test(answer(true, false), &mut event), Flow::Continue);
    assert_eq!(test(answer(false, false), &mut event), Flow::Cancel);
    assert_eq!(test(answer(false, true), &mut event), Flow::Continue);
    for error in [
        PermissionError::HandlerFailed,
        PermissionError::NotInitialized,
        PermissionError::Unregistered,
        PermissionError::Recursive,
    ] {
        assert_eq!(test(Err(error), &mut event), Flow::Cancel);
    }
    // An affirmative policy still cannot overwrite a core or bridge claims.
    event.pos = BlockPos::new(0, 64, 0);
    assert_eq!(test(answer(false, true), &mut event), Flow::Cancel);
    event.pos = pos;
    event.structure = true;
    event.origin = BlockPos::new(30, 64, 0);
    assert_eq!(test(answer(false, true), &mut event), Flow::Cancel);
    event.structure = false;
    event.player = None;
    assert_eq!(
        plugin.block_growth_candidate_pre(&Level(None), &mut event),
        Flow::Cancel
    );
    event.fertilized = false;
    assert_eq!(
        plugin.block_growth_candidate_pre(&Level(None), &mut event),
        Flow::Continue
    );
}

#[test]
fn miner_chest_uses_the_current_container_flag_even_for_an_offline_owner() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = claim(dir.path());
    let mut host = TestHost {
        fake: FakeHost::new(),
        ..Default::default()
    };
    let topic = "slimefun:industrial_miner_chest";
    let payload = |id, pos| {
        serde_json::json!({"player": format!("{id}"), "dimension": WORLD, "position": pos})
            .to_string()
    };
    let check = |host: &TestHost, topic, payload_json: &str| {
        plugin.mod_action_pre(
            host,
            &mut mod_api::ModActionPreEvent {
                topic,
                payload_json,
                cancelled: false,
            },
        )
    };
    let inside = payload(GUEST, [1, 64, 0]);
    {
        let mut service = plugin.service();
        let flags = &mut service.index.areas.get_mut(&OWNER).unwrap().flags;
        flags.insert(Flag::Container, false);
        flags.insert(Flag::Build, true);
    }
    host.shared_answer = Some((GUEST.as_u128(), answer(false, false)));
    assert_eq!(check(&host, topic, &inside), Flow::Cancel);
    assert_eq!(
        check(&host, topic, &payload(GUEST, [50, 64, 0])),
        Flow::Continue
    );
    assert_eq!(
        check(&host, "slimefun:multiblock_interact", &inside),
        Flow::Continue
    );
    assert_eq!(
        check(&host, "foreign:industrial_miner_chest", ""),
        Flow::Continue
    );
    for invalid in [
        "{}",
        "null",
        "[]",
        r#"{"player":"bad","dimension":"minecraft:overworld","position":[0,0,0]}"#,
    ] {
        assert_eq!(check(&host, topic, invalid), Flow::Cancel);
    }
    host.shared_answer = Some((OWNER.as_u128(), answer(false, false)));
    assert_eq!(
        check(&host, topic, &payload(OWNER, [1, 64, 0])),
        Flow::Continue
    );
    host.shared_answer = Some((GUEST.as_u128(), answer(false, true)));
    assert_eq!(check(&host, topic, &inside), Flow::Continue);
    assert_eq!(
        check(&host, topic, &payload(GUEST, [0, 64, 0])),
        Flow::Cancel
    );
    host.shared_answer = Some((GUEST.as_u128(), answer(false, false)));
    assert_eq!(check(&host, topic, &inside), Flow::Cancel);
    {
        let mut service = plugin.service();
        service.remember(GUEST, "Guest").unwrap();
        let claim = service.index.areas.get_mut(&OWNER).unwrap();
        claim.flags.insert(Flag::Build, false);
        claim.members.insert(
            "guest".into(),
            Member {
                name: "Guest".into(),
                flags: [(Flag::Container, true)].into(),
            },
        );
    }
    assert_eq!(check(&host, topic, &inside), Flow::Continue);
    plugin
        .service()
        .index
        .areas
        .get_mut(&OWNER)
        .unwrap()
        .members
        .clear();
    assert_eq!(check(&host, topic, &inside), Flow::Cancel);
    host.fake.join(GUEST.as_u128(), 22).name = "Guest".into();
    host.shared_answer = Some((GUEST.as_u128(), answer(false, true)));
    assert_eq!(check(&host, topic, &inside), Flow::Continue);
    host.shared_answer = Some((GUEST.as_u128(), Err(PermissionError::HandlerFailed)));
    assert_eq!(check(&host, topic, &inside), Flow::Cancel);
}
