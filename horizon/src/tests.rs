use crate::model::{Area, AreaIndex, ExpansionDirection, Flag, Member, Volume};
use crate::service::{Actor, Service};
use crate::store::{Store, parse};
use std::{collections::BTreeMap, fs};
use uuid::Uuid;

const OWNER: Uuid = Uuid::from_u128(1);
const GUEST: Uuid = Uuid::from_u128(2);

pub(crate) fn area(id: u128, pos: [i32; 3], edge: i32) -> Area {
    Area::new(
        Uuid::from_u128(id),
        "world".into(),
        Some(OWNER),
        "Owner".into(),
        vec![Volume::sized(pos, [edge; 3], "0".into()).unwrap()],
    )
}

#[test]
fn paper_admin_diagnostics_show_localized_counters_and_recent_explosions() {
    use mod_api::{
        CommandInvocation, CommandSource, DimensionKey, ExplosionBlocksEvent, PermissionLevel,
        RunModCommandEvent, testing::FakeHost,
    };

    let dir = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    let mut host = FakeHost::new();
    let source = CommandSource::Console {
        permission: PermissionLevel::Owners,
    };
    let mut run = |subcommand: &str| {
        let command = CommandInvocation::new(
            vec!["pa".into(), subcommand.into()],
            Vec::new(),
            DimensionKey::OVERWORLD,
            [0.0; 3],
        );
        let event = RunModCommandEvent {
            source: &source,
            command: &command,
            cancelled: false,
        };
        crate::commands::run(&plugin, &mut host, &event)
            .unwrap()
            .into_iter()
            .map(|text| {
                assert_eq!(
                    text.content,
                    mod_api::text::TextContent::Literal("[PurtmarsArea] ".into())
                );
                let mod_api::text::TextContent::Literal(ref value) = text.children[0].content
                else {
                    panic!("expected diagnostic text")
                };
                value.clone()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(run("mirror"), ["保护拦截计数（本次启动）："]);
    assert_eq!(
        run("explosions"),
        [
            "最近 10 次爆炸（本次启动，新到旧）：",
            "尚未收到爆炸方块事件"
        ]
    );

    {
        let mut service = plugin.service();
        service.start(dir.path().into());
        for flag in [Flag::Fire, Flag::Build, Flag::Build] {
            service.denial(GUEST, flag);
        }
        for x in 0..12 {
            let entity_source = x % 2 == 0;
            service.explosion(&mut ExplosionBlocksEvent {
                dimension: "minecraft:overworld",
                source_id: if entity_source {
                    "minecraft:tnt_minecart"
                } else {
                    "minecraft:air"
                },
                entity_source,
                origin: [x, 64, 0],
                local_second: 13 * 3_600 + 41 * 60 + if entity_source { 0 } else { 12 },
                blocks: &mut Vec::new(),
                cancelled: false,
            });
        }
    }
    assert_eq!(
        run("settings"),
        [
            "已启用世界 1 个，领地上限 10 个，单个领地成员上限 100 人",
            "成员输入时限 60 秒，水平扩建边长上限 64 格",
            "边界粒子每 2 秒刷新，范围 50 格，间距 1.5 格，每人每轮上限 500 个",
        ]
    );
    {
        let mut service = plugin.service();
        let settings = &mut service.config.as_mut().unwrap().settings;
        settings.area_limit = -1;
        settings.member_limit = -1;
        settings.member_input_timeout = 800;
        settings.particle.period = 0;
        settings.particle.budget = 9000;
        settings.particle.range = 600.0;
        settings.particle.distance = 0.01;
    }
    assert_eq!(
        run("settings"),
        [
            "已启用世界 1 个，领地上限 0 个，单个领地成员上限 0 人",
            "成员输入时限 300 秒，水平扩建边长上限 64 格",
            "边界粒子每 1 秒刷新，范围 128 格，间距 0.5 格，每人每轮上限 2000 个",
        ]
    );
    assert_eq!(
        run("mirror"),
        [
            "保护拦截计数（本次启动）：",
            "建筑与水桶: 2",
            "火焰蔓延与燃烧: 1"
        ]
    );
    let explosions = run("explosions");
    assert_eq!(explosions[0], "最近 10 次爆炸（本次启动，新到旧）：");
    assert_eq!(explosions.len(), 11);
    for (row, x) in explosions[1..].iter().zip((2..12).rev()) {
        let time_source = if x % 2 == 0 {
            "13:41 | TNT_MINECART"
        } else {
            "13:41:12 | BLOCK:AIR"
        };
        assert_eq!(
            row,
            &format!("{time_source} | world {x},64,0 | 候选方块 0 | 受保护 0 | 未命中保护范围"),
        );
    }
}

mod core_inventory;
mod member_lookup;
mod movement;
mod paper_snapshots;
mod paper_worlds;
mod shared_permissions;

pub(crate) mod entity_interaction_host {
    use mod_api::{
        Backend, BackendMut, BackendMutRef, BackendRef, EntityRef, Host, Identifier, LivingRef,
        PermissionValue, PlayerRef, Players, ServerHost, Text, TextFormError,
        prelude::{
            ConfigHost, EntitiesBackend, EntitiesHost, ItemsHost, LivingHost, PlayersBackend,
            PlayersBackendMut, PlayersClientBackend, PlayersHost, PlayersServerHost,
            ServicesServerHost,
        },
        testing::FakeHost,
    };

    pub(super) const STAND: u32 = 31;
    pub(super) const PIG: u32 = 32;
    #[derive(Default)]
    pub(crate) struct TestHost {
        pub(super) batches: Vec<usize>,
        pub(crate) fake: FakeHost,
        pub(crate) cached_profile: Option<mod_api::GameProfile>,
        pub(crate) played: Option<u128>,
        pub(super) position: [f64; 3],
        pub(super) permissions: Option<super::named_policy::Policy>,
        pub(super) shared_answer: Option<(
            u128,
            Result<mod_api::PermissionRead, mod_api::PermissionError>,
        )>,
    }

    impl Host for TestHost {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(mod_api::__private::parts_installation::backend_ref(self))
        }
    }
    impl EntitiesHost for TestHost {
        fn entity(&self, id: u32) -> Option<EntityRef> {
            self.fake.entity(id)
        }
    }
    impl PlayersHost for TestHost {
        fn player(&self, uuid: u128) -> Option<PlayerRef> {
            self.fake.player(uuid)
        }
        fn permission_query_shared(
            &self,
            node: &mod_api::PermissionNode,
            uuid: u128,
            contexts: &[mod_api::PermissionContext],
        ) -> Result<mod_api::PermissionRead, mod_api::PermissionError> {
            if let Some((expected, answer)) = &self.shared_answer {
                assert_eq!(*expected, uuid);
                assert_eq!(node.name, crate::permissions::BYPASS);
                assert!(contexts.is_empty());
                return answer.clone();
            }
            self.permission_query_read(node, uuid, contexts)
        }
    }
    impl LivingHost for TestHost {
        fn living(&self, entity: EntityRef) -> Option<LivingRef> {
            matches!(entity.id(), STAND | PIG).then(|| LivingRef::new(entity))
        }
    }
    impl ConfigHost for TestHost {
        fn dimension(&self) -> &'static str {
            "minecraft:overworld"
        }
    }
    impl ItemsHost for TestHost {
        fn item_key(&self, id: &Identifier) -> Option<mod_api::ItemKey> {
            self.fake.item_key(id)
        }
    }
    mod_api::impl_host_areas!(TestHost, except(config, entities, items, living, players));

    impl Backend for TestHost {}
    impl EntitiesBackend for TestHost {
        fn entity_position(&self, _: EntityRef) -> Option<[f64; 3]> {
            Some(self.position)
        }
        fn entity_block_position(&self, entity: EntityRef) -> Option<[i32; 3]> {
            (entity.id() == STAND || self.server_players().iter().any(|p| p.entity() == entity))
                .then(|| crate::block_position(self.position))
        }
    }
    impl PlayersBackend for TestHost {
        fn player_name(&self, player: PlayerRef) -> Option<String> {
            self.fake.player_name(player)
        }
        fn player_dimension(&self, player: PlayerRef) -> Option<Identifier> {
            self.fake.player_dimension(player)
        }
        fn player_permission_level(&self, _: PlayerRef) -> Option<u8> {
            Some(0)
        }
    }
    impl PlayersClientBackend for TestHost {}
    mod_api::impl_backend_areas!(TestHost, except(entities, players));

    impl ServerHost for TestHost {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(mod_api::__private::parts_installation::backend_mut_ref(
                self,
            ))
        }
    }
    impl Players for TestHost {
        fn server_players(&self) -> Vec<PlayerRef> {
            self.fake.players.server_players()
        }

        fn acting_player(&self) -> Option<PlayerRef> {
            self.fake.players.acting_player()
        }

        fn player_by_name(&self, name: &str) -> Option<PlayerRef> {
            self.server_players().into_iter().find(|&player| {
                self.player_name(player)
                    .is_some_and(|account| account.eq_ignore_ascii_case(name))
            })
        }
    }
    impl ServicesServerHost for TestHost {
        fn players(&self) -> &dyn Players {
            self
        }
    }
    impl PlayersServerHost for TestHost {
        fn profile_by_name(&self, name: &str) -> Option<mod_api::GameProfile> {
            self.cached_profile
                .clone()
                .filter(|p| p.name.eq_ignore_ascii_case(name))
        }
        fn player_last_played(&self, uuid: u128) -> Option<i64> {
            (self.played == Some(uuid)).then_some(123)
        }

        fn permission_query_read(
            &self,
            node: &mod_api::PermissionNode,
            uuid: u128,
            _: &[mod_api::PermissionContext],
        ) -> Result<mod_api::PermissionRead, mod_api::PermissionError> {
            if let Some(policy) = &self.permissions {
                return policy.answer(node, uuid);
            }
            Ok(mod_api::PermissionRead {
                value: PermissionValue::Boolean(node.name == crate::permissions::CREATE),
                builtin: true,
            })
        }
    }
    impl mod_api::prelude::ModStateServerHost for TestHost {
        fn notify_mod_events(&mut self, topics: &[&str], payloads_json: &[&str]) -> bool {
            assert_eq!(topics.len(), payloads_json.len());
            self.batches.push(topics.len());
            for (&topic, &payload) in topics.iter().zip(payloads_json) {
                mod_api::dispatch_mod_event(self, topic, payload);
            }
            true
        }
    }
    mod_api::impl_server_host_areas!(TestHost, except(mod_state, players, services));
    impl BackendMut for TestHost {}
    impl PlayersBackendMut for TestHost {
        fn player_title_times(&mut self, _: PlayerRef, _: i32, _: i32, _: i32) -> bool {
            true
        }
        fn player_subtitle(&mut self, _: PlayerRef, _: Text) -> Result<bool, TextFormError> {
            Ok(true)
        }
        fn player_title(&mut self, _: PlayerRef, _: Text) -> Result<bool, TextFormError> {
            Ok(true)
        }
        fn player_tell(&mut self, _: PlayerRef, _: Text) -> Result<bool, TextFormError> {
            Ok(true)
        }
    }
    mod_api::impl_backend_mut_areas!(TestHost, except(players));
}

#[test]
fn armor_stand_equipment_checks_the_stands_latest_position_and_container_permission() {
    use entity_interaction_host::{STAND, TestHost};
    use mod_api::{ModEntry, testing::FakeHost};

    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    {
        let mut service = plugin.service();
        service.start(dir.path().into());
        let mut claim = area(1, [0, 64, 0], 8);
        claim.flags.insert(Flag::Build, true);
        claim.flags.insert(Flag::Container, false);
        service.index.add(claim).unwrap();
    }
    let mut host = TestHost {
        fake: FakeHost::new(),
        position: [5.0, 64.0, 0.0],
        ..Default::default()
    };
    host.fake.join(OWNER.as_u128(), 11).name = "Owner".into();
    host.fake.join(GUEST.as_u128(), 12).name = "Guest".into();
    host.fake.level.entity(STAND, "minecraft:armor_stand");
    let swap = |host: &mut TestHost, actor: Uuid, stand: u32| {
        let mut cancel = false;
        mod_api::dispatch_armor_stand_manipulate(
            host,
            actor.as_u128(),
            "Player",
            stand as i32,
            "head",
            &mut cancel,
        );
        cancel
    };
    let mods = [ModEntry::new("purtmarsarea", Box::new(plugin))].into();
    mod_api::testing::with_dispatch(mods, || {
        assert!(!swap(&mut host, GUEST, STAND));
        host.position = [-3.1, 64.0, 0.0];
        assert!(swap(&mut host, GUEST, STAND));
        assert!(!swap(&mut host, OWNER, STAND));
        assert!(!swap(&mut host, GUEST, STAND + 1));
        host.position = [-4.1, 64.0, 0.0];
        assert!(!swap(&mut host, GUEST, STAND));
    });
}

#[test]
fn exact_bounds_and_negative_chunk_lookup() {
    let a = area(1, [-16, 64, -16], 8);
    assert_eq!(a.volumes[0].min, [-20, 60, -20]);
    assert_eq!(a.volumes[0].max, [-13, 67, -13]);
    let mut index = AreaIndex::default();
    index.add(a).unwrap();
    assert!(index.at("world", [-20, 60, -20]).is_some());
    assert!(index.at("world", [-13, 67, -13]).is_some());
    assert!(index.at("world", [-12, 67, -13]).is_none());
    assert!(index.at("world_nether", [-13, 67, -13]).is_none());
}

#[test]
fn ruler_fallthrough_consumes_only_the_matching_recent_click() {
    let mut service = Service::default();
    let world = "minecraft:overworld";
    let nether = "minecraft:the_nether";
    service.record_ruler_block_click(OWNER, world, 1000);
    assert!(!service.take_ruler_fallthrough(GUEST, world, 1020));
    assert!(service.take_ruler_fallthrough(OWNER, world, 1100));
    assert!(!service.take_ruler_fallthrough(OWNER, world, 1101));

    service.record_ruler_block_click(OWNER, world, 2000);
    assert!(!service.take_ruler_fallthrough(OWNER, nether, 2020));
    service.record_ruler_block_click(OWNER, world, 3000);
    assert!(!service.take_ruler_fallthrough(OWNER, world, 3151));
    service.record_ruler_block_click(OWNER, world, 4000);
    service.quit(OWNER);
    assert!(!service.take_ruler_fallthrough(OWNER, world, 4010));
}

#[test]
fn large_claim_can_be_inside_the_volume_but_out_of_particle_range() {
    let volume = Volume::new([0, 64, 0], [-64, 0, -64], [64, 132, 64], "0".into()).unwrap();
    let settings = crate::store::Particle::default();
    let points = |viewer| crate::presentation::boundary_points([&volume].into_iter(), viewer, &settings);
    assert!(points([0.5, 64.0, 0.5]).is_empty());
    assert!(!points([-63.5, 64.0, -63.5]).is_empty());
}

#[test]
fn overlap_rules_cover_the_whole_cuboid() {
    let mut index = AreaIndex::default();
    index.add(area(1, [0, 64, 0], 64)).unwrap();
    assert!(index.add(area(2, [0, 64, 0], 8)).is_err());
    assert!(index.add(area(2, [35, 64, 0], 8)).is_err());
    index.add(area(2, [36, 64, 0], 8)).unwrap();
    index.add(area(3, [0, 100, 0], 8)).unwrap();
}

#[test]
fn non_lava_flow_checks_both_endpoints_and_the_destination_core() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    let mut claim = area(1, [0, 64, 0], 8);
    claim.flags.insert(Flag::Build, true);
    claim.flags.insert(Flag::Lava, true);
    claim.flags.insert(Flag::Water, false);
    service.index.add(claim.clone()).unwrap();

    let dim = "minecraft:overworld";
    let inside = [1, 64, 0];
    let outside = [20, 64, 0];
    let core = [0, 64, 0];
    assert!(service.blocks_flow(dim, inside, outside, Flag::Water));
    assert!(service.blocks_flow(dim, outside, inside, Flag::Water));
    assert!(!service.blocks_flow(dim, outside, [21, 64, 0], Flag::Water));
    assert!(!service.blocks_flow(dim, outside, inside, Flag::Lava));

    service.index = AreaIndex::default();
    claim.flags.insert(Flag::Water, true);
    service.index.add(claim).unwrap();
    assert!(!service.blocks_flow(dim, inside, outside, Flag::Water));
    assert!(!service.blocks_flow(dim, outside, inside, Flag::Water));
    assert!(service.blocks_flow(dim, outside, core, Flag::Water));
}

#[test]
fn falling_rules_distinguish_the_original_claim_from_external_or_unknown_origins() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    let mut claim = area(1, [0, 64, 0], 8);
    service.index.add(claim.clone()).unwrap();
    let dim = "minecraft:overworld";
    let inside = [0, 63, 0];
    let outside = [0, 68, 0];
    assert!(service.blocks_falling(dim, [0, 64, 0], Some((dim, [0, 64, 0]))));
    assert!(!service.blocks_falling(dim, inside, Some((dim, [0, 66, 0]))));
    assert!(service.blocks_falling(dim, inside, Some((dim, outside))));
    assert!(service.blocks_falling(dim, inside, Some(("minecraft:the_nether", inside))));
    assert!(service.blocks_falling(dim, inside, None));
    assert!(!service.blocks_falling(dim, outside, Some((dim, inside))));

    service.index = AreaIndex::default();
    claim.flags.insert(Flag::Falling, true);
    service.index.add(claim).unwrap();
    assert!(!service.blocks_falling(dim, inside, Some((dim, outside))));
    assert!(service.blocks_falling(dim, [0, 64, 0], None));
}

#[test]
fn devices_use_saved_owner_and_member_uuids_without_a_live_player_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    let mut claim = area(1, [0, 64, 0], 8);
    claim.flags.insert(Flag::Build, false);
    claim.members.insert(
        GUEST.to_string(),
        Member {
            name: "FormerName".into(),
            flags: [(Flag::Build, true)].into(),
        },
    );
    service.index.add(claim).unwrap();
    let dim = "minecraft:overworld";
    let stranger = Uuid::from_u128(3);
    assert!(service.allows_device_build(OWNER, None, false, dim, [0, 63, 0], None));
    assert!(service.allows_device_build(GUEST, None, false, dim, [0, 63, 0], None));
    assert!(!service.allows_device_build(stranger, None, false, dim, [0, 63, 0], None));
    assert!(service.allows_device_build(stranger, None, true, dim, [0, 63, 0], None));
    assert!(!service.allows_device_build(OWNER, None, true, dim, [0, 64, 0], None));
}

#[test]
fn projectile_veto_matches_only_the_original_damage_attempt() {
    use crate::combat::{Shot, target_flag};
    use mod_api::entity::health::HurtSource;

    let mut service = Service::default();
    let shot = Shot::at_impact("minecraft:spectral_arrow", 21, 11, 12).unwrap();
    service.denied_shots.insert(shot, None);
    let another = Shot::at_impact("minecraft:trident", 31, 11, 12).unwrap();
    service.denied_shots.insert(another, None);
    let other_shooter = Shot::at_impact("minecraft:arrow", 41, 13, 12).unwrap();
    service.denied_shots.insert(other_shooter, None);
    let impact = HurtSource {
        damage_type: "minecraft:arrow",
        causing: 11,
        direct: 21,
        position: None,
    };
    let denied = |target, source| {
        Shot::at_damage(target, &source).is_some_and(|hit| service.denied_shots.contains_key(&hit))
    };
    assert!(denied(12, impact));
    assert!(denied(
        12,
        HurtSource {
            damage_type: "minecraft:trident",
            direct: 31,
            ..impact
        }
    ));
    assert!(denied(
        12,
        HurtSource {
            causing: 13,
            direct: 41,
            ..impact
        }
    ));
    assert!(!denied(
        12,
        HurtSource {
            causing: 11,
            direct: 41,
            ..impact
        }
    ));
    assert!(!denied(13, impact));
    assert!(!denied(
        12,
        HurtSource {
            causing: 0,
            ..impact
        }
    ));
    assert!(!denied(
        12,
        HurtSource {
            direct: 22,
            ..impact
        }
    ));
    assert!(!denied(
        12,
        HurtSource {
            damage_type: "minecraft:trident",
            ..impact
        }
    ));
    assert!(!denied(
        12,
        HurtSource {
            damage_type: "minecraft:magic",
            ..impact
        }
    ));
    assert_eq!(target_flag("minecraft:end_crystal", false), Flag::Build);
    assert_eq!(target_flag("minecraft:oak_boat", false), Flag::Build);
    assert_eq!(
        target_flag("minecraft:armor_stand", true),
        Flag::DamageAnimals
    );
    assert_eq!(target_flag("minecraft:zombie", true), Flag::DamageMonster);
    assert_eq!(target_flag("minecraft:slime", true), Flag::DamageAnimals);
    assert_eq!(
        target_flag("minecraft:ender_dragon", true),
        Flag::DamageAnimals
    );
}

#[test]
fn mob_swings_reach_damage_without_reporting_a_denial_at_click_time() {
    use entity_interaction_host::{PIG, TestHost};
    use mod_api::{ModEntry, testing::FakeHost};

    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    {
        let mut service = plugin.service();
        service.start(dir.path().into());
        service.index.add(area(1, [0, 64, 0], 8)).unwrap();
    }
    let mut host = TestHost {
        fake: FakeHost::new(),
        position: [0.0, 64.0, 0.0],
        ..Default::default()
    };
    host.fake.join(GUEST.as_u128(), 22).name = "Guest".into();
    host.fake.players.acting = Some(GUEST.as_u128());
    host.fake.level.entity(PIG, "minecraft:pig");
    host.fake.level.entity(24, "minecraft:item_frame");
    let mods = [ModEntry::new("purtmarsarea", Box::new(plugin))].into();
    mod_api::testing::with_dispatch(mods, || {
        for (id, kind, denied) in [
            (PIG as i32, "minecraft:pig", false),
            (24, "minecraft:item_frame", true),
        ] {
            let mut canceled = false;
            mod_api::dispatch_attack_entity(
                &mut host,
                "minecraft:overworld",
                id,
                kind,
                [0.0, 64.0, 0.0],
                &mut canceled,
            );
            assert_eq!(canceled, denied, "{kind}");
        }
    });
}

#[test]
fn armor_stand_swings_report_only_damage_reaching_the_damage_hook() {
    use entity_interaction_host::{STAND, TestHost};
    use mod_api::{DamagePlayer, LevelHost, LevelRandomHost, ModEntry, testing::FakeHost};

    struct Level;
    impl LevelHost for Level {}
    impl LevelRandomHost for Level {}

    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    {
        let mut service = plugin.service();
        service.start(dir.path().into());
        let mut claim = area(1, [0, 64, 0], 8);
        claim.flags.insert(Flag::DamageAnimals, false);
        service.index.add(claim).unwrap();
    }
    let admitted = plugin.service.clone();
    let dimension = "minecraft:overworld";
    let target = "minecraft:armor_stand";
    let inside = [1.5, 64.0, 0.0];
    let mut host = TestHost {
        fake: FakeHost::new(),
        position: inside,
        ..Default::default()
    };
    host.fake.join(GUEST.as_u128(), 22).name = "Guest".into();
    host.fake.players.acting = Some(GUEST.as_u128());
    host.fake.level.entity(STAND, target);

    let guest = DamagePlayer {
        uuid: GUEST.as_u128(),
        name: "Guest".into(),
        permission: 0,
        dimension: dimension.into(),
        position: [5.0, 64.0, 0.0],
    };
    let owner = DamagePlayer {
        uuid: OWNER.as_u128(),
        name: "RenamedOwner".into(),
        ..guest.clone()
    };

    let mods = [ModEntry::new("purtmarsarea", Box::new(plugin))].into();
    mod_api::testing::with_dispatch(mods, || {
        let mut canceled = false;
        mod_api::dispatch_attack_entity(
            &mut host,
            dimension,
            STAND as i32,
            target,
            inside,
            &mut canceled,
        );
        assert!(
            !canceled,
            "a swing has not passed the stand's immunity checks"
        );
        assert!(admitted.lock().unwrap().denials.is_empty());

        let damage = |player, position| {
            let mut canceled = false;
            mod_api::dispatch_entity_damage_target_pre(
                &mut Level, dimension, target, position, true, Some(player), &mut canceled,
            );
            canceled
        };
        assert!(damage(&guest, inside));
        assert!(!damage(&guest, [5.0, 64.0, 0.0]));
        assert!(!damage(&owner, inside));
        let service = admitted.lock().unwrap();
        assert_eq!(service.denials.get(&Flag::DamageAnimals), Some(&1));
        assert_eq!(service.pending_notices.len(), 1);
        assert_eq!(service.pending_notices[0].0, GUEST);
    });
}

#[test]
fn end_fight_projectile_denial_is_reported_once_when_the_hit_reaches_damage() {
    use crate::combat::Shot;
    use mod_api::{EntityInvulnerabilityCheckEvent, Hooks, LevelSide, entity::health::HurtSource};
    struct Level;
    impl mod_api::LevelHost for Level {}

    let plugin = crate::Mod::default();
    let shot = Shot::at_impact("minecraft:arrow", 21, 11, 12).unwrap();
    plugin.service().denied_shots.insert(shot, Some((GUEST, Flag::Build)));
    let source = HurtSource { damage_type: "minecraft:arrow", causing: 11, direct: 21, position: None };
    let check = |entity, invulnerable| {
        let mut event = EntityInvulnerabilityCheckEvent {
            entity, kind: "minecraft:end_crystal", source: &source,
            original_invulnerability: invulnerable, invulnerable,
        };
        plugin.entity_invulnerability_check(LevelSide::Server(&Level), &mut event);
        event.invulnerable
    };
    assert!(check(12, true));
    assert!(!check(13, false));
    assert!(plugin.service().denials.is_empty());
    assert!(check(12, false));
    assert!(check(12, false));
    let service = plugin.service();
    assert_eq!(service.denials[&Flag::Build], 1);
    assert_eq!(service.pending_notices, [(GUEST, "此处不允许：建筑与水桶".to_owned())]);
}

#[test]
fn ordinary_crop_maturation_and_protected_spread_have_distinct_events() {
    use mod_api::{BlockPos, HookId, LevelDimension, ModEntry};
    struct Level;
    impl mod_api::LevelHost for Level {}

    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    let core = [0, 64, 0];
    {
        let mut service = plugin.service();
        service.start(dir.path().into());
        service.index.add(area(1, core, 8)).unwrap();
    }
    let pos = BlockPos { x: 0, y: 64, z: 0 };
    let mods = [ModEntry::new("purtmarsarea", Box::new(plugin))].into();
    mod_api::testing::with_dispatch(mods, || {
        assert!(!mod_api::__private::listened(HookId::CropGrowPre));
        let mut cancel = false;
        mod_api::dispatch_block_spread(
            &Level, LevelDimension::Overworld, "growth", BlockPos { y: 63, ..pos }, pos, &mut cancel,
        );
        assert!(cancel);
    });
}

#[test]
fn growth_filters_the_structure_boundary_and_then_the_fertilizer_actor() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    service.index.add(area(1, [0, 64, 0], 8)).unwrap();
    let world = "minecraft:overworld";
    let outside = [4, 64, 0];
    let inside = [3, 64, 0];
    let owner = Actor {
        uuid: OWNER,
        name: "Owner".into(),
        operator: false,
        named: Default::default(),
    };
    let guest = Actor {
        uuid: GUEST,
        name: "Guest".into(),
        operator: false,
        named: Default::default(),
    };
    assert!(service.blocks_growth(world, outside, inside, true, false, None));
    assert!(!service.blocks_growth(world, inside, [2, 64, 0], true, false, None));
    assert!(service.blocks_growth(world, inside, [0, 64, 0], true, false, None));
    assert!(service.blocks_growth(world, outside, inside, true, true, Some(&owner)));
    assert!(!service.blocks_growth(world, outside, inside, false, true, Some(&owner)));
    assert!(service.blocks_growth(world, inside, [2, 64, 0], true, true, Some(&guest)));
    assert!(service.blocks_growth(world, inside, [2, 64, 0], false, true, None));
    assert!(!service.blocks_growth(world, inside, outside, true, true, Some(&guest)));
    assert_eq!(service.denials.get(&Flag::Build), Some(&1));
}

#[test]
fn paper_vehicle_and_inventory_holders_use_container_permission() {
    for kind in [
        "minecraft:oak_boat",
        "minecraft:bamboo_chest_raft",
        "minecraft:oak_chest_boat",
        "minecraft:chest_minecart",
        "minecraft:hopper_minecart",
        "minecraft:horse",
        "minecraft:spawner_minecart",
        "minecraft:pig",
        "minecraft:strider",
        "minecraft:donkey",
        "minecraft:camel_husk",
        "minecraft:trader_llama",
        "minecraft:nautilus",
        "minecraft:zombie_nautilus",
        "minecraft:happy_ghast",
    ] {
        assert!(crate::paper_vehicle(kind), "{kind}");
        assert_eq!(
            crate::entity_interaction(kind, Some("minecraft:lead".into())),
            Flag::Container,
            "{kind}"
        );
    }
    for kind in [
        "minecraft:allay",
        "minecraft:piglin",
        "minecraft:pillager",
        "minecraft:player",
    ] {
        assert!(!crate::paper_vehicle(kind), "{kind}");
        assert_eq!(crate::entity_interaction(kind, None), Flag::Container);
    }
    for merchant in ["minecraft:villager", "minecraft:wandering_trader"] {
        assert_eq!(crate::entity_interaction(merchant, None), Flag::Trade);
    }
    assert_eq!(
        crate::entity_interaction("minecraft:cow", Some("minecraft:lead".into())),
        Flag::Leash
    );
    assert_eq!(
        crate::entity_interaction("minecraft:cow", None),
        Flag::Build
    );
}

#[test]
fn the_piston_checks_fragile_blocks_and_papers_retract_directions() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    service.index.add(area(1, [0, 64, 0], 8)).unwrap();
    let dim = "minecraft:overworld";
    let east = [1, 0, 0];
    let west = [-1, 0, 0];
    let base = [1, 63, 0];
    assert!(!service.blocks_piston(dim, base, east, [[2, 63, 0]].into_iter()));
    assert!(service.blocks_piston(dim, base, east, [[3, 63, 0]].into_iter()));
    assert!(service.blocks_piston(dim, base, east, [[0, 64, 0]].into_iter()));
    assert_eq!(crate::piston_protection_direction(east, true, true), east);
    assert_eq!(crate::piston_protection_direction(west, false, true), east);
    assert_eq!(crate::piston_protection_direction(west, false, false), west);
    // The empty retract faces east, and the Paper listener checks west of the base.
    assert!(!service.blocks_piston(dim, [3, 63, 0], west, std::iter::empty()));
    assert!(service.blocks_piston(dim, [-4, 63, 0], west, std::iter::empty()));
}

#[test]
fn physical_redstone_uses_player_interaction_or_natural_build_permission() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    let mut claim = area(1, [0, 64, 0], 8);
    claim.flags.insert(Flag::RedstonePerform, true);
    service.index.add(claim).unwrap();
    let guest = Actor {
        uuid: GUEST,
        name: "Guest".into(),
        operator: false,
        named: Default::default(),
    };
    let dim = "minecraft:overworld";
    let plate = [1, 64, 0];
    let redstone = Flag::Redstone;
    assert!(service.blocks_physical_trigger(dim, plate, Some(&guest), redstone));
    assert!(service.blocks_physical_trigger(dim, plate, None, redstone));
    assert!(!service.blocks_physical_trigger(dim, [4, 64, 0], Some(&guest), redstone));
    service
        .index
        .areas
        .get_mut(&OWNER)
        .unwrap()
        .flags
        .insert(Flag::Redstone, true);
    assert!(!service.blocks_physical_trigger(dim, plate, Some(&guest), redstone));
    assert!(service.blocks_physical_trigger(dim, plate, None, redstone));
    service
        .index
        .areas
        .get_mut(&OWNER)
        .unwrap()
        .flags
        .insert(Flag::Build, true);
    assert!(!service.blocks_physical_trigger(dim, plate, None, redstone));
}

#[test]
fn turtle_eggs_use_natural_build_only_for_non_players() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    let core = [0, 64, 0];
    let mut claim = area(1, core, 8);
    claim.flags.insert(Flag::Build, false);
    claim.flags.insert(Flag::Redstone, true);
    service.index.add(claim).unwrap();
    let dim = "minecraft:overworld";

    assert!(service.blocks_egg_trample(dim, core, false));
    assert!(service.blocks_egg_trample(dim, [1, 64, 0], false));
    assert!(!service.blocks_egg_trample(dim, core, true));
    assert!(!service.blocks_egg_trample(dim, [20, 64, 0], false));

    let claim = service.index.areas.get_mut(&OWNER).unwrap();
    claim.flags.insert(Flag::Build, true);
    claim.flags.insert(Flag::Redstone, false);
    assert!(!service.blocks_egg_trample(dim, core, false));
}

#[test]
fn farmland_trampling_uses_build_for_players_and_the_natural_claim() {
    use mod_api::{FarmlandTramplePreEvent, Flow, Hooks, LoopReader, LoopSide, OwningLoop};

    struct EmptyLoop;
    impl LoopReader for EmptyLoop {
        fn registry(&self, _: &str) -> Option<std::sync::Arc<[String]>> {
            None
        }
        fn setting(&self, _: &str, _: &str) -> Option<String> {
            None
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    let mut claim = area(1, [0, 64, 0], 8);
    claim.flags.insert(Flag::Redstone, true);
    {
        let mut service = plugin.service();
        service.start(directory.path().into());
        service.index.add(claim).unwrap();
    }
    let context = OwningLoop::new(LoopSide::Server, &EmptyLoop);
    let trample = |pos, player: Option<Uuid>| {
        plugin.farmland_trample_pre(
            &context,
            &mut FarmlandTramplePreEvent {
                dimension: "minecraft:overworld",
                pos,
                player: player.map(|id| id.as_u128()),
                name: if player == Some(OWNER) {
                    "Owner"
                } else {
                    "Guest"
                },
                permission_level: 0,
                cancelled: false,
            },
        )
    };
    let field = [1, 64, 0];
    assert_eq!(trample(field, Some(GUEST)), Flow::Cancel);
    assert_eq!(trample(field, None), Flow::Cancel);
    assert_eq!(trample(field, Some(OWNER)), Flow::Continue);
    assert_eq!(trample([0, 64, 0], Some(OWNER)), Flow::Cancel);
    assert_eq!(trample([20, 64, 0], Some(GUEST)), Flow::Continue);

    plugin
        .service()
        .index
        .areas
        .get_mut(&OWNER)
        .unwrap()
        .flags
        .insert(Flag::Build, true);
    assert_eq!(trample(field, Some(GUEST)), Flow::Continue);
    assert_eq!(trample(field, None), Flow::Continue);
}

#[test]
fn standing_on_dripleaf_requires_build_and_preserves_a_core_even_for_its_owner() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    let mut claim = area(1, [0, 64, 0], 8);
    claim.flags.insert(Flag::Redstone, true);
    service.index.add(claim).unwrap();
    let owner = Actor {
        uuid: OWNER,
        name: "Owner".into(),
        operator: false,
        named: Default::default(),
    };
    let guest = Actor {
        uuid: GUEST,
        name: "Guest".into(),
        operator: false,
        named: Default::default(),
    };
    let dim = "minecraft:overworld";
    let leaf = [1, 64, 0];
    let build = Flag::Build;
    assert!(!service.blocks_physical_trigger(dim, leaf, Some(&owner), build));
    assert!(service.blocks_physical_trigger(dim, leaf, Some(&guest), build));
    assert!(service.blocks_physical_trigger(dim, leaf, None, build));
    assert!(service.blocks_physical_trigger(dim, [0, 64, 0], Some(&owner), build));
    assert!(!service.blocks_physical_trigger(dim, [4, 64, 0], None, build));
}

#[test]
fn growth_spread_uses_natural_build_at_each_target_and_keeps_the_core_protected() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    let mut service = plugin.service();
    service.start(dir.path().into());
    let mut claim = area(1, [0, 64, 0], 8);
    claim.flags.insert(Flag::Fire, true);
    service.index.add(claim).unwrap();
    drop(service);

    let dimension = "minecraft:overworld";
    let growth = |target| plugin.protect_natural(dimension, target, Flag::Build);
    assert_eq!(growth([1, 64, 0]), mod_api::Flow::Cancel);
    assert_eq!(growth([4, 64, 0]), mod_api::Flow::Continue);
    plugin
        .service()
        .index
        .areas
        .get_mut(&OWNER)
        .unwrap()
        .flags
        .insert(Flag::Build, true);
    assert_eq!(growth([1, 64, 0]), mod_api::Flow::Continue);
    assert_eq!(growth([0, 64, 0]), mod_api::Flow::Cancel);
}

#[test]
fn copper_chests_check_container_permission_before_opening() {
    for wax in ["", "waxed_"] {
        for stage in ["", "exposed_", "weathered_", "oxidized_"] {
            let block = format!("minecraft:{wax}{stage}copper_chest");
            assert_eq!(
                crate::interaction_flag(&block),
                Some(Flag::Container),
                "{block}"
            );
        }
    }
    assert_eq!(crate::interaction_flag("custom:copper_chest"), None);
}

#[test]
fn paper_block_clicks_use_the_classification_before_inventory_opening() {
    use crate::interaction_flag;
    assert_eq!(
        interaction_flag("minecraft:decorated_pot"),
        Some(Flag::Container)
    );
    assert_eq!(
        interaction_flag("minecraft:oak_shelf"),
        Some(Flag::Container)
    );
    assert_eq!(interaction_flag("minecraft:ender_chest"), None);
    assert_eq!(interaction_flag("minecraft:dragon_egg"), Some(Flag::Build));
    assert_eq!(interaction_flag("minecraft:iron_door"), Some(Flag::Door));
    assert_eq!(interaction_flag("minecraft:cake"), Some(Flag::Cake));
    assert_eq!(interaction_flag("minecraft:candle_cake"), None);
    assert_eq!(
        interaction_flag("minecraft:red_candle_cake"),
        Some(Flag::Cake)
    );
    assert_eq!(
        interaction_flag("minecraft:stone_pressure_plate"),
        Some(Flag::Redstone)
    );
}

#[test]
fn only_a_double_chest_menu_checks_the_connected_half_across_a_claim_boundary() {
    use crate::chest_partner;
    let left = [15, 64, 0];
    for (facing, right) in [
        ("north", [16, 64, 0]),
        ("south", [14, 64, 0]),
        ("east", [15, 64, 1]),
        ("west", [15, 64, -1]),
    ] {
        for block in [
            "minecraft:chest",
            "minecraft:trapped_chest",
            "minecraft:waxed_oxidized_copper_chest",
        ] {
            let mut blocks = BTreeMap::from([
                (left, (block, "left", facing)),
                (right, (block, "right", facing)),
            ]);
            let partner = |pos, blocks: &BTreeMap<_, _>| {
                chest_partner("minecraft:generic_9x6", pos, |p| {
                    let &(name, side, facing): &(&str, _, _) = blocks.get(&p)?;
                    Some((name.to_owned(), side, facing))
                })
            };
            assert_eq!(partner(left, &blocks), Some(right));
            assert_eq!(partner(right, &blocks), Some(left));
            for half in [
                (block, "single", facing),
                (block, "left", facing),
                (block, "right", "up"),
                ("minecraft:ender_chest", "right", facing),
            ] {
                blocks.insert(right, half);
                assert_eq!(partner(left, &blocks), None);
            }
        }
    }
    assert_eq!(
        chest_partner("minecraft:generic_9x3", left, |_| panic!("single inventory")),
        None,
    );
}

#[test]
fn workbench_protects_the_dispenser_selected_by_the_actual_horizontal_structure() {
    use crate::slimefun::workbench_dispenser;
    const WORKBENCH: [i32; 3] = [3, 64, 0];
    const BELOW: [i32; 3] = [3, 63, 0];
    let east = [4, 64, 0];
    let south = [3, 64, 1];
    let west = [2, 64, 0];
    let north = [3, 64, -1];
    let mut blocks = BTreeMap::from([
        (east, "minecraft:dispenser"),
        (south, "minecraft:dispenser"),
        (west, "minecraft:bookshelf"),
        (north, "minecraft:bookshelf"),
        (BELOW, "minecraft:dispenser"),
    ]);
    let selected = |blocks: &BTreeMap<_, &str>| {
        workbench_dispenser(WORKBENCH, |pos| {
            blocks.get(&pos).copied().map(str::to_owned)
        })
    };

    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    service.index.add(area(1, [8, 64, 0], 8)).unwrap();
    let guest = Actor {
        uuid: GUEST,
        name: "Guest".into(),
        operator: false,
        named: Default::default(),
    };
    let dim = "minecraft:overworld";
    assert_eq!(selected(&blocks), Some(east));
    assert!(!service.allowed(&guest, dim, selected(&blocks).unwrap(), Flag::Container));
    assert!(service.allowed(&guest, dim, BELOW, Flag::Container));

    blocks.remove(&west);
    assert_eq!(selected(&blocks), Some(east));
    blocks.remove(&east);
    assert_eq!(selected(&blocks), Some(south));
    blocks.insert(north, "minecraft:chiseled_bookshelf");
    assert_eq!(selected(&blocks), Some(BELOW));
    blocks.insert(east, "minecraft:bookshelf");
    blocks.insert(west, "minecraft:dispenser");
    blocks.remove(&south);
    assert_eq!(selected(&blocks), Some(west));
    blocks.insert(south, "minecraft:bookshelf");
    blocks.insert(north, "minecraft:dispenser");
    blocks.remove(&west);
    assert_eq!(selected(&blocks), Some(north));
    blocks.remove(&north);
    blocks.remove(&BELOW);
    assert_eq!(selected(&blocks), None);
}

#[test]
fn pressure_chamber_guard_requires_every_block_in_one_axis() {
    let center = [4, 65, -3];
    for axis in [0, 2] {
        let mut blocks = BTreeMap::from([
            ([4, 66, -3], "minecraft:glass"),
            ([4, 67, -3], "minecraft:dispenser"),
        ]);
        for dy in 0..3 {
            for side in [-1, 1] {
                let mut pos = [4, 65 + dy, -3];
                pos[axis] += side;
                blocks.insert(
                    pos,
                    if dy == 2 {
                        "minecraft:smooth_stone_slab"
                    } else {
                        "minecraft:piston"
                    },
                );
            }
        }
        assert_eq!(
            crate::slimefun::pressure_chamber(center, |pos| blocks
                .get(&pos)
                .map(|s| (*s).to_owned())),
            Some([4, 67, -3])
        );
        let mut broken = [4, 66, -3];
        broken[axis] -= 1;
        blocks.remove(&broken);
        assert_eq!(
            crate::slimefun::pressure_chamber(center, |pos| blocks
                .get(&pos)
                .map(|s| (*s).to_owned())),
            None
        );
    }
}

#[test]
fn pvp_uses_the_shooters_current_level_and_the_victims_block() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    let mut claim = area(1, [0, 64, 0], 8);
    claim.flags.insert(Flag::Pvp, false);
    service.index.add(claim).unwrap();
    let overworld = "minecraft:overworld";
    let nether = "minecraft:the_nether";
    let inside = [0, 64, 0];
    let outside = [5, 64, 0];
    assert!(crate::combat::denies_pvp(
        &service,
        Some((overworld, inside)),
        nether,
        [5.0, 64.0, 0.0]
    ));
    assert!(crate::combat::denies_pvp(
        &service,
        Some((nether, outside)),
        overworld,
        [-3.1, 64.0, 0.0]
    ));
    assert!(!crate::combat::denies_pvp(
        &service,
        Some((nether, inside)),
        overworld,
        [5.0, 64.0, 0.0]
    ));
}

#[test]
fn location_targeted_pvp_uses_only_the_landing_blocks_natural_policy() {
    use crate::combat::{denies_pvp, denies_pvp_at};

    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    let overworld = "minecraft:overworld";
    let nether = "minecraft:the_nether";
    let protected = [0, 64, 0];
    let open = [5, 64, 0];
    assert!(!denies_pvp_at(&service, overworld, protected));
    service.start(dir.path().into());
    let mut claim = area(1, protected, 8);
    claim.flags.insert(Flag::Pvp, false);
    service.index.add(claim).unwrap();

    assert!(denies_pvp_at(&service, overworld, protected));
    assert!(!denies_pvp_at(&service, nether, protected));
    assert!(!denies_pvp_at(&service, overworld, open));
    assert!(denies_pvp(
        &service,
        Some((overworld, protected)),
        overworld,
        open.map(f64::from),
    ));
}

#[test]
fn creature_spawn_flags_follow_living_entities_instead_of_spawn_categories() {
    use crate::creature_spawn_flag;

    for kind in [
        "minecraft:armor_stand",
        "minecraft:iron_golem",
        "minecraft:ender_dragon",
        "minecraft:slime",
    ] {
        assert_eq!(creature_spawn_flag(kind, true), Some(Flag::SpawnAnimals));
    }
    assert_eq!(
        creature_spawn_flag("minecraft:zombie", true),
        Some(Flag::SpawnMonster)
    );
    assert_eq!(creature_spawn_flag("minecraft:player", true), None);
    for kind in ["minecraft:item", "minecraft:oak_boat", "minecraft:arrow"] {
        assert_eq!(creature_spawn_flag(kind, false), None);
    }
}

#[test]
fn damage_uses_player_responsibility_or_natural_rules_by_victim_kind() {
    use crate::combat::denies_entity_damage as denied;
    assert_eq!(
        crate::combat::target_flag("minecraft:shulker", true),
        Flag::DamageAnimals
    );
    assert_eq!(
        crate::combat::target_flag("minecraft:ghast", true),
        Flag::DamageAnimals
    );
    assert_eq!(
        crate::combat::target_flag("minecraft:piglin", true),
        Flag::DamageMonster
    );
    use mod_api::entity::health::DamagePlayer;
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    let mut claim = area(1, [0, 64, 0], 8);
    claim.flags.insert(Flag::Pvp, false);
    service.index.add(claim).unwrap();
    let dim = "minecraft:overworld";
    let inside = [0.0, 64.0, 0.0];
    let guest = DamagePlayer {
        uuid: GUEST.as_u128(),
        name: "Guest".into(),
        permission: 0,
        dimension: dim.into(),
        position: [9.0, 64.0, 0.0],
    };
    let owner = DamagePlayer {
        uuid: OWNER.as_u128(),
        name: "Renamed".into(),
        ..guest.clone()
    };
    assert!(!denied(
        &mut service,
        dim,
        inside,
        "minecraft:player",
        true,
        None,
        None
    ));
    assert!(denied(
        &mut service,
        dim,
        inside,
        "minecraft:player",
        true,
        Some(&owner),
        None
    ));
    assert!(!denied(
        &mut service,
        dim,
        inside,
        "minecraft:pig",
        true,
        None,
        None
    ));
    assert!(denied(
        &mut service,
        dim,
        inside,
        "minecraft:pig",
        true,
        Some(&guest),
        None
    ));
    assert!(!denied(
        &mut service,
        dim,
        inside,
        "minecraft:pig",
        true,
        Some(&owner),
        None
    ));
    assert!(denied(
        &mut service,
        dim,
        inside,
        "minecraft:oak_boat",
        false,
        None,
        None
    ));
    assert!(denied(
        &mut service,
        dim,
        inside,
        "minecraft:oak_boat",
        false,
        Some(&guest),
        None
    ));
    assert!(!denied(
        &mut service,
        dim,
        inside,
        "minecraft:oak_boat",
        false,
        Some(&owner),
        None
    ));
}

#[test]
fn owner_uuid_survives_rename_and_member_uses_independent_defaults() {
    let mut a = area(1, [0, 64, 0], 8);
    a.flags.insert(Flag::Build, true);
    a.members.insert(
        GUEST.to_string(),
        Member {
            name: "Member".into(),
            flags: BTreeMap::new(),
        },
    );
    assert!(a.allows(Flag::Build, OWNER, "OwnerRenamed", false));
    assert!(!a.is_owner(GUEST, "Owner"));
    assert!(!a.allows(Flag::Build, GUEST, "MemberRenamed", false));
    assert!(a.allows(Flag::Build, Uuid::from_u128(3), "Guest", false));
    a.members
        .get_mut(&GUEST.to_string())
        .unwrap()
        .flags
        .insert(Flag::Build, true);
    assert!(a.allows(Flag::Build, GUEST, "Member", false));
}

#[test]
fn schema_two_keeps_inclusive_legacy_radius_and_upgrades_to_schema_three() {
    let dir = tempfile::tempdir().unwrap();
    let original = "schema: 2
areas:
  00000000-0000-0000-0000-000000000001:
    world: world
    owner-uuid: 00000000-0000-0000-0000-000000000002
    owner-name: Owner
    volumes:
    - {x: -16, y: 64, z: 0, rx: 8, ry: 8, rz: 8, core: '0'}
    flags: {build: false}
    members:
      00000000-0000-0000-0000-000000000003:
        name: Member
        flags: {build: true}
";
    fs::write(dir.path().join("areas.yml"), original).unwrap();
    let store = Store::new(dir.path().into());
    let one = store.load().unwrap();
    let record = one.areas.get(&OWNER).unwrap();
    assert_eq!(record.volumes[0].min, [-24, 56, -8]);
    assert_eq!(record.volumes[0].max, [-8, 72, 8]);
    store.save(&one).unwrap();
    assert_eq!(store.load().unwrap().areas, one.areas);
    assert!(
        fs::read_to_string(dir.path().join("areas.yml"))
            .unwrap()
            .starts_with("schema: 3")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("areas.yml.bak")).unwrap(),
        original
    );
}

#[test]
fn corrupt_record_prevents_load_and_preserves_original() {
    let dir = tempfile::tempdir().unwrap();
    let bad = "schema: 3\nareas: [bad]";
    fs::write(dir.path().join("areas.yml"), bad).unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    assert!(service.error.is_some());
    assert!(service.save().is_err());
    let guest = Actor {
        uuid: GUEST,
        name: "Guest".into(),
        operator: false,
        named: Default::default(),
    };
    assert!(!service.allowed(&guest, "minecraft:overworld", [0, 64, 0], Flag::Build));
    assert_eq!(
        fs::read_to_string(dir.path().join("areas.yml")).unwrap(),
        bad
    );
    assert!(parse("schema: 42\nareas: {}").is_err());
}

#[test]
fn saving_recovers_the_current_disk_snapshot_or_locks_until_reloaded() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("areas.yml");
    let backup = dir.path().join("areas.yml.bak");
    let mut service = Service::default();
    service.start(dir.path().into());
    service
        .change(|index, _| index.add(area(1, [0, 64, 0], 8)))
        .unwrap();
    let mut on_disk = Store::new(dir.path().into()).load().unwrap();
    on_disk.areas.get_mut(&OWNER).unwrap().name = "磁盘上的领地".into();
    Store::new(dir.path().into()).save(&on_disk).unwrap();
    fs::remove_file(&backup).unwrap();
    fs::create_dir(&backup).unwrap();
    let contents = fs::read(&file).unwrap();
    assert!(service.save().unwrap_err().starts_with("修改未完成："));
    assert!(service.ready().is_ok());
    assert_eq!(service.index.areas[&OWNER].name, "磁盘上的领地");
    assert_eq!(fs::read(&file).unwrap(), contents);
    fs::remove_dir(&backup).unwrap();
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(service.save().unwrap_err().starts_with("修改未完成："));
    assert!(service.error.is_some());
    assert_eq!(
        service.ready().err().as_deref(),
        Some("领地系统已锁定，请联系管理员修复配置或数据")
    );
    assert!(!service.natural("minecraft:overworld", [1000, 64, 1000], Flag::Build));
    fs::remove_dir(&file).unwrap();
    fs::write(&file, &contents).unwrap();
    service.reload(|_| Ok(())).unwrap();
    assert!(service.ready().is_ok());
    assert_eq!(service.index.areas[&OWNER].name, "磁盘上的领地");
}

#[test]
fn help_preserves_paper_colors_and_admin_visibility_and_info_checks_health_first() {
    use mod_api::{
        CommandInvocation, CommandSource, DimensionKey, PermissionLevel, RunModCommandEvent,
        testing::FakeHost, text::TextContent,
    };
    let plugin = crate::Mod::default();
    let mut host = FakeHost::new();
    let mut run = |verb: &str, permission| {
        let source = CommandSource::Console { permission };
        let command = CommandInvocation::new(
            vec!["pa".into(), verb.into()],
            Vec::new(),
            DimensionKey::OVERWORLD,
            [0.; 3],
        );
        crate::commands::run(
            &plugin,
            &mut host,
            &RunModCommandEvent {
                source: &source,
                command: &command,
                cancelled: false,
            },
        )
    };
    let guest = run("help", PermissionLevel::All).unwrap();
    let admin = run("help", PermissionLevel::Owners).unwrap();
    assert_eq!(guest.len(), 3);
    assert_eq!(admin.len(), 4);
    assert_eq!(guest[0].style.color.as_deref(), Some("yellow"));
    assert_eq!(guest[0].children[0].style.color.as_deref(), Some("white"));
    assert_eq!(
        guest[1].content,
        TextContent::Literal("/pa set 权限 true/false [成员] | name 名称".into())
    );
    assert_eq!(admin[2].style.color.as_deref(), Some("gray"));
    assert_eq!(guest[2], admin[3]);
    assert!(matches!(run("save", PermissionLevel::All),Err(message) if message=="需要管理员权限"));
    let directory = tempfile::tempdir().unwrap();
    plugin.service().start(directory.path().into());
    assert!(
        matches!(run("info", PermissionLevel::Owners),Err(message) if message=="该命令只能由玩家执行")
    );
    let saved = run("save", PermissionLevel::Owners).unwrap();
    assert_eq!(
        saved[0].children[0].content,
        TextContent::Literal("领地数据已保存".into())
    );
    plugin.service().error = Some("测试锁定".into());
    assert!(
        matches!(run("info", PermissionLevel::Owners),Err(message) if message=="领地系统已锁定，请联系管理员修复配置或数据")
    );
}

#[test]
fn info_lists_members_in_insertion_order_after_deletion_and_a_save_reload() {
    use entity_interaction_host::TestHost;
    use mod_api::{
        CommandInvocation, CommandSource, DimensionKey, PermissionLevel, RunModCommandEvent,
        testing::FakeHost, text::TextContent,
    };

    let plugin = crate::Mod::default();
    let dir = tempfile::tempdir().unwrap();
    {
        let mut service = plugin.service();
        service.start(dir.path().into());
        let mut claim = area(1, [0, 64, 0], 8);
        for name in ["Zulu", "Middle", "Alpha"] {
            claim.members.insert(
                name.to_lowercase(),
                Member {
                    name: name.into(),
                    flags: BTreeMap::new(),
                },
            );
        }
        claim.members.shift_remove("middle");
        service.index.add(claim).unwrap();
        service.save().unwrap();
        service.reload(|_| Ok(())).unwrap();
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = TestHost {
        fake: FakeHost::new(),
        position: [0.0, 64.0, 0.0],
        ..Default::default()
    };
    host.fake.join(GUEST.as_u128(), 22).name = "Guest".into();
    let player = mod_api::prelude::PlayersHost::player(&host, GUEST.as_u128()).unwrap();
    let source = CommandSource::Player {
        player,
        permission: PermissionLevel::All,
    };
    let command = CommandInvocation::new(
        vec!["pa".into(), "info".into()],
        Vec::new(),
        DimensionKey::OVERWORLD,
        [0.0; 3],
    );
    let lines = crate::commands::run(
        &plugin,
        &mut host,
        &RunModCommandEvent {
            source: &source,
            command: &command,
            cancelled: false,
        },
    )
    .unwrap();
    assert_eq!(lines.len(), 4);
    assert_eq!(
        lines[0].content,
        TextContent::Literal("[PurtmarsArea] ".into())
    );
    for line in &lines[1..] {
        assert_eq!(line.style.color.as_deref(), Some("gray"));
    }
    assert_eq!(
        lines[3].content,
        TextContent::Literal("成员：Zulu, Alpha | 扩展 0".into())
    );
}

#[test]
fn paper_management_commands_match_feedback_and_persist_the_edit() {
    use entity_interaction_host::TestHost;
    use mod_api::{
        CommandArgument, CommandArgumentValue, CommandInvocation, CommandSource, DimensionKey,
        PermissionLevel, RunModCommandEvent, prelude::PlayersHost, testing::FakeHost,
    };

    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    {
        let mut service = plugin.service();
        service.start(dir.path().into());
        service.index.add(area(1, [0, 64, 0], 8)).unwrap();
    }
    let mut host = TestHost {
        fake: FakeHost::new(),
        position: [0.0, 64.0, 0.0],
        ..Default::default()
    };
    host.fake.join(OWNER.as_u128(), 11).name = "Owner".into();
    host.fake.join(GUEST.as_u128(), 12).name = "Guest".into();
    let owner = CommandSource::Player {
        player: host.player(OWNER.as_u128()).unwrap(),
        permission: PermissionLevel::All,
    };
    let guest = CommandSource::Player {
        player: host.player(GUEST.as_u128()).unwrap(),
        permission: PermissionLevel::All,
    };
    let console = CommandSource::Console {
        permission: PermissionLevel::Owners,
    };
    let mut run = |root: &str, source: &CommandSource, verb: &str, args: &[(&str, &str)]| {
        let command = CommandInvocation::new(
            vec![root.into(), verb.into()],
            args.iter()
                .map(|&(key, value)| {
                    let value = if matches!(
                        key,
                        "member" | "flag" | "allowed" | "core" | "target" | "count"
                    ) {
                        CommandArgumentValue::Custom {
                            kind: "purtmarsarea:completion_word".into(),
                            value: value.into(),
                        }
                    } else {
                        CommandArgumentValue::String(value.into())
                    };
                    CommandArgument::new(key.into(), value)
                })
                .collect(),
            DimensionKey::OVERWORLD,
            [0.0, 64.0, 0.0],
        );
        crate::commands::run(
            &plugin,
            &mut host,
            &RunModCommandEvent {
                source,
                command: &command,
                cancelled: false,
            },
        )
    };

    let set_usage = "/pa set 权限 true/false [成员]";
    for (source, args) in [
        (&console, &[][..]),
        (&guest, &[("flag", "build")][..]),
        (
            &owner,
            &[
                ("flag", "build"),
                ("allowed", "true"),
                ("member", "Guest"),
                ("extra", "extra"),
            ][..],
        ),
    ] {
        assert_eq!(run("pa", source, "set", args).unwrap_err(), set_usage);
    }
    for (args, feedback) in [
        (
            &[("flag", "teleport"), ("allowed", "invalid")][..],
            "管理员已锁定该权限",
        ),
        (
            &[
                ("flag", "flow-water"),
                ("allowed", "invalid"),
                ("member", "Guest"),
            ][..],
            "环境权限不能单独设置给成员",
        ),
        (
            &[("flag", "build"), ("allowed", "invalid")][..],
            "权限值只能为 true 或 false",
        ),
    ] {
        assert_eq!(run("pa", &owner, "set", args).unwrap_err(), feedback);
    }
    assert!(plugin.service().index.areas[&OWNER].flags.is_empty());

    let member = &[("member", "Guest")];
    assert_eq!(
        run("pa", &guest, "add", member).unwrap_err(),
        "只有领地主人或管理员可以管理"
    );
    assert_eq!(
        run("pa", &owner, "add", member).unwrap(),
        [crate::message("成员已更新")]
    );
    assert_eq!(
        run(
            "area",
            &owner,
            "set",
            &[("flag", "build"), ("allowed", "FALSE"), ("member", "Guest")],
        )
        .unwrap(),
        [crate::message("已设置 建筑与水桶：false")]
    );
    let saved = || Store::new(dir.path().into()).load().unwrap();
    let member_key = GUEST.to_string();
    assert_eq!(
        saved().areas[&OWNER].members[&member_key]
            .flags
            .get(&Flag::Build),
        Some(&false)
    );
    assert_eq!(
        run("purtmarsarea", &owner, "remove", member).unwrap(),
        [crate::message("成员已更新")]
    );
    assert!(!saved().areas[&OWNER].members.contains_key(&member_key));

    let name = "界".repeat(30) + "🌱";
    assert_eq!(
        run("pa", &owner, "name", &[("name", &name)]).unwrap(),
        [crate::message("领地名称已更新")]
    );
    assert_eq!(
        run("pa", &owner, "name", &[("name", &format!("{name}界"))]).unwrap_err(),
        "内容过长"
    );
    assert_eq!(
        run("pa", &owner, "name", &[("name", " \t ")]).unwrap_err(),
        "/pa name 名称"
    );
    assert_eq!(saved().areas[&OWNER].name, name);

    let legacy = dir.path().join("legacy-save");
    fs::create_dir(&legacy).unwrap();
    let source_file = legacy.join("world.yml");
    let source_data = b"100,64,0: {owner: Owner, size: {x: 4, y: 4, z: 4}, index: 0}\n";
    fs::write(&source_file, source_data).unwrap();
    assert_eq!(
        run("pa", &console, "import", &[]).unwrap(),
        [crate::message("旧数据已导入，原文件保留在 legacy-save")]
    );
    assert_eq!(fs::read(source_file).unwrap(), source_data);
    assert!(saved().at("world", [100, 64, 0]).is_some());

    let item_usage = "/pa item 核心编号 [在线玩家] [数量]";
    assert_eq!(run("pa", &console, "item", &[]).unwrap_err(), item_usage);
    assert_eq!(
        run("pa", &console, "item", &[("core", "0")]).unwrap_err(),
        "该命令只能由玩家执行"
    );
    assert_eq!(
        run(
            "pa",
            &console,
            "item",
            &[("core", "0"), ("target", "Offline"), ("count", "invalid")],
        )
        .unwrap_err(),
        "玩家不在线"
    );
    for (count, error) in [
        ("0", "数量必须为 1..64"),
        ("65", "数量必须为 1..64"),
        ("-1", "数量必须为 1..64"),
        ("all", "For input string: \"all\""),
    ] {
        assert_eq!(
            run(
                "pa",
                &console,
                "item",
                &[("core", "0"), ("target", "Guest"), ("count", count)],
            )
            .unwrap_err(),
            error
        );
    }
    assert_eq!(
        run(
            "pa",
            &console,
            "item",
            &[("core", "missing"), ("target", "Guest"), ("count", "+1")],
        )
        .unwrap_err(),
        "未知核心：missing"
    );
    assert_eq!(
        run(
            "pa",
            &console,
            "item",
            &[
                ("core", "0"),
                ("target", "Guest"),
                ("count", "1"),
                ("extra", "extra")
            ],
        )
        .unwrap_err(),
        item_usage
    );
    plugin.service().error = Some("测试锁定".into());
    assert_eq!(
        run("pa", &console, "item", &[]).unwrap_err(),
        "领地系统已锁定，请联系管理员修复配置或数据"
    );
}

#[test]
fn retired_occupation_messages_do_not_require_a_player_healthy_store_or_claim() {
    use entity_interaction_host::TestHost;
    use mod_api::{
        CommandArgument, CommandArgumentValue, CommandInvocation, CommandSource, DimensionKey,
        PermissionLevel, RunModCommandEvent, prelude::PlayersHost, testing::FakeHost,
    };

    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    {
        let mut service = plugin.service();
        service.start(dir.path().into());
        service.index.add(area(1, [0, 64, 0], 8)).unwrap();
        service.save().unwrap();
    }
    let disk = fs::read(dir.path().join("areas.yml")).unwrap();
    let mut host = TestHost {
        fake: FakeHost::new(),
        position: [0.0, 64.0, 0.0],
        ..Default::default()
    };
    host.fake.join(GUEST.as_u128(), 12).name = "Guest".into();
    let guest = CommandSource::Player {
        player: host.player(GUEST.as_u128()).unwrap(),
        permission: PermissionLevel::All,
    };
    let console = CommandSource::Console {
        permission: PermissionLevel::All,
    };
    let verify = |host: &mut TestHost| {
        for (alias, source) in [("pa", &guest), ("area", &console), ("purtmarsarea", &guest)] {
            for verb in ["welcome", "farewell"] {
                let command = CommandInvocation::new(
                    vec![alias.into(), verb.into()],
                    vec![CommandArgument::new(
                        "message".into(),
                        CommandArgumentValue::String("不会保存的文本".into()),
                    )],
                    DimensionKey::OVERWORLD,
                    host.position,
                );
                let response = crate::commands::run(
                    &plugin,
                    host,
                    &RunModCommandEvent {
                        source,
                        command: &command,
                        cancelled: false,
                    },
                );
                assert_eq!(
                    response.unwrap_err(),
                    "占领提示采用固定样式，自动显示实际领地主人"
                );
            }
        }
    };
    verify(&mut host);
    host.position = [100.0, 64.0, 0.0];
    verify(&mut host);
    plugin.service().error = Some("测试锁定".into());
    verify(&mut host);
    assert_eq!(fs::read(dir.path().join("areas.yml")).unwrap(), disk);
}

#[test]
fn another_plugins_block_denial_preserves_the_item_decision_and_does_not_open_a_core() {
    use mod_api::{
        BlockClick, BlockHit, Flow, Hand, Hooks, HostSide, InteractionResult, LevelDimension,
        LogicalSide, RightClickBlockEvent, TriState, testing::FakeHost,
    };
    let dir = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    let mut host = FakeHost::new();
    let pos = [0, 64, 0];
    {
        let mut service = plugin.service();
        service.start(dir.path().into());
        service.index.add(area(1, pos, 8)).unwrap();
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    host.join(OWNER.as_u128(), 11);
    let click = BlockClick::from(mod_api::__private::built::BlockClick {
        side: LogicalSide::Server,
        dimension: LevelDimension::Overworld,
        pos,
        hit: BlockHit::new(pos.map(f64::from), [0, 1, 0], false),
        hand: Hand::Main,
        stack: None,
        player: OWNER.as_u128(),
        player_entity_id: 11,
    });
    let mut answer = InteractionResult::Pass;
    let mut item = TriState::True;
    let outcome = plugin.right_click_block(
        HostSide::Server(&mut host),
        &mut RightClickBlockEvent {
            click: &click,
            use_block: &mut TriState::False,
            use_item: &mut item,
            cancellation_result: &mut answer,
            cancelled: false,
        },
    );
    assert_eq!(outcome, Flow::Continue);
    assert_eq!(item, TriState::True);
    assert_eq!(answer, InteractionResult::Pass);
    assert!(plugin.service().menus.is_empty());
}

#[test]
fn locked_right_clicks_deny_both_hands_on_cores_and_wilderness_for_guests_and_admins() {
    use mod_api::{
        BlockClick, BlockHit, Flow, Hand, Hooks, HostSide, InteractionResult, LevelDimension,
        LogicalSide, RightClickBlockEvent, TriState, testing::FakeHost,
    };

    let dir = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    let mut host = FakeHost::new();
    {
        let mut service = plugin.service();
        service.start(dir.path().into());
        service.index.add(area(1, [0, 64, 0], 8)).unwrap();
        service
            .config
            .as_mut()
            .unwrap()
            .settings
            .permission_nodes
            .insert(
                OWNER,
                [
                    ("PurtmarsArea.bypass".into(), true),
                    ("PurtmarsArea.command.admin".into(), true),
                ]
                .into(),
            );
        service.error = Some("测试锁定".into());
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    for (uuid, id) in [(OWNER, 11), (GUEST, 12)] {
        host.join(uuid.as_u128(), id);
        for pos in [[0, 64, 0], [128, 64, 0]] {
            for hand in [Hand::Main, Hand::Off] {
                let hit = BlockHit::new(pos.map(f64::from), [0, 1, 0], false);
                let click = BlockClick::from(mod_api::__private::built::BlockClick {
                    side: LogicalSide::Server,
                    dimension: LevelDimension::Overworld,
                    pos,
                    hit,
                    hand,
                    stack: None,
                    player: uuid.as_u128(),
                    player_entity_id: id as i32,
                });
                let mut answer = InteractionResult::Pass;
                let outcome = plugin.right_click_block(
                    HostSide::Server(&mut host),
                    &mut RightClickBlockEvent {
                        click: &click,
                        use_block: &mut TriState::Default,
                        use_item: &mut TriState::Default,
                        cancellation_result: &mut answer,
                        cancelled: hand == Hand::Off,
                    },
                );
                assert_eq!(outcome, Flow::Cancel);
                assert_eq!(answer, InteractionResult::Fail);
            }
        }
    }
    let service = plugin.service();
    assert_eq!(service.denials, BTreeMap::from([(Flag::Build, 8)]));
    assert_eq!(
        service.pending_notices,
        vec![
            (OWNER, "领地系统已锁定，请联系管理员".into()),
            (GUEST, "领地系统已锁定，请联系管理员".into())
        ]
    );
    assert!(service.menus.is_empty());
    drop(service);
    let mut service = plugin.service();
    service.clock_millis += 1002;
    assert!(service.deny_locked_block_click(
        GUEST,
        "minecraft:overworld",
        [128, 64, 0],
        Hand::Off,
        None
    ));
    assert_eq!(service.pending_notices.len(), 3);
    assert_eq!(service.denials[&Flag::Build], 9);
}

#[test]
fn locked_air_item_use_is_cancelled_before_either_hand_can_use_its_item() {
    use mod_api::{
        Flow, Hand, Hooks, HostSide, Identifier, InteractionResult, ItemClick, ItemStack,
        LevelDimension, LogicalSide, RightClickItemEvent, prelude::ItemsHost, testing::FakeHost,
    };
    let plugin = crate::Mod::default();
    let mut host = FakeHost::new();
    let id = Identifier::parse("minecraft:snowball").unwrap();
    host.registries.resolve_items([id.clone()]).unwrap();
    let stack = ItemStack::new(host.item_key(&id).unwrap(), 4).unwrap();
    host.join(GUEST.as_u128(), 12);
    plugin.service().error = Some("测试锁定".into());
    for hand in [Hand::Main, Hand::Off] {
        let click = ItemClick::from(mod_api::__private::built::ItemClick {
            side: LogicalSide::Server,
            dimension: LevelDimension::Overworld,
            pos: [0, 64, 0],
            hand,
            stack: &stack,
            player: GUEST.as_u128(),
            player_entity_id: 12,
        });
        let mut answer = InteractionResult::Pass;
        let outcome = plugin.right_click_item(
            HostSide::Server(&mut host),
            &mut RightClickItemEvent {
                click: &click,
                cancellation_result: &mut answer,
                cancelled: hand == Hand::Off,
            },
        );
        assert_eq!(outcome, Flow::Cancel);
        assert_eq!(answer, InteractionResult::Fail);
    }
    let service = plugin.service();
    assert_eq!(service.denials[&Flag::Build], 2);
    assert_eq!(service.pending_notices.len(), 1);
}

#[test]
fn locked_item_use_matches_the_block_hand_and_stack_or_counts_a_new_event() {
    use mod_api::{Hand, Identifier, ItemStack, prelude::ItemsHost, testing::FakeHost};
    let mut host = FakeHost::new();
    let ids = ["minecraft:paper", "minecraft:stick"].map(|id| Identifier::parse(id).unwrap());
    host.registries.resolve_items(ids.clone()).unwrap();
    let stack = ItemStack::new(host.item_key(&ids[0]).unwrap(), 1).unwrap();
    let another_count = ItemStack::new(stack.item(), 3).unwrap();
    let stick = ItemStack::new(host.item_key(&ids[1]).unwrap(), 1).unwrap();
    let mut named = stack.clone();
    named
        .set_components([("minecraft:custom_name".into(), crate::cores::text("标记"))].into())
        .unwrap();
    let dimension = "minecraft:overworld";
    let pos = [2, 65, 3];
    let mut service = Service::default();
    assert!(!service.deny_locked_block_click(GUEST, dimension, pos, Hand::Main, Some(&stack)));
    assert!(!service.deny_locked_item_click(GUEST, dimension, Hand::Off, &stack, || panic!()));
    service.error = Some("锁定".into());
    for (hand, held, hit, world, repeated) in [
        (Hand::Main, &another_count, Some(pos), dimension, true),
        (Hand::Main, &stack, None, dimension, false),
        (Hand::Off, &stack, Some(pos), dimension, false),
        (Hand::Main, &named, Some(pos), dimension, false),
        (Hand::Main, &stick, Some(pos), dimension, false),
        (Hand::Main, &stack, Some([3, 65, 3]), dimension, false),
        (Hand::Main, &stack, Some(pos), "minecraft:the_nether", false),
    ] {
        let start = service.denials.get(&Flag::Build).copied().unwrap_or(0);
        assert!(service.deny_locked_block_click(GUEST, dimension, pos, Hand::Main, Some(&stack)));
        assert!(service.deny_locked_item_click(GUEST, world, hand, held, || hit));
        assert_eq!(
            service.denials[&Flag::Build] - start,
            if repeated { 1 } else { 2 }
        );
        // Only a ray that actually hit a block consumes Paper's preceding block event.
        let before = service.denials[&Flag::Build];
        assert!(service.deny_locked_item_click(GUEST, dimension, Hand::Main, &stack, || Some(pos)));
        assert_eq!(
            service.denials[&Flag::Build] - before,
            u64::from(hit.is_some())
        );
    }
    assert_eq!(service.pending_notices.len(), 1);
    assert!(service.deny_locked_block_click(GUEST, dimension, pos, Hand::Main, Some(&stack)));
    service.queue_denial(OWNER, Flag::Pick);
    service.quit(GUEST);
    assert_eq!(service.pending_notices.len(), 1);
    assert_eq!(service.pending_notices[0].0, OWNER);
    assert!(service.deny_locked_item_click(GUEST, dimension, Hand::Off, &stack, || panic!()));
    assert_eq!(service.pending_notices.len(), 2);
    assert_eq!(service.pending_notices[1].0, GUEST);
}

#[test]
fn failed_mutation_keeps_in_memory_protected_land() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    service
        .change(|index, _| index.add(area(1, [0, 64, 0], 8)))
        .unwrap();
    fs::create_dir(dir.path().join("areas.yml.bak")).unwrap();
    assert!(service.remove_core(OWNER, [0, 64, 0]).is_err());
    assert!(service.at("minecraft:overworld", [0, 64, 0]).is_some());
}

#[test]
fn one_protected_candidate_blocks_the_batch_and_preserves_core_when_explosions_are_allowed() {
    use mod_api::ExplosionBlocksEvent;

    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    service.index.add(area(1, [0, 64, 0], 8)).unwrap();
    let blast = |service: &mut Service, dimension, positions: &[_]| {
        let mut blocks = positions.to_vec();
        service.explosion(&mut ExplosionBlocksEvent {
            dimension,
            source_id: "minecraft:creeper",
            entity_source: true,
            origin: [4, 65, -1],
            local_second: 59,
            blocks: &mut blocks,
            cancelled: false,
        });
        blocks
    };
    let overworld = "minecraft:overworld";
    assert!(
        blast(
            &mut service,
            overworld,
            &[[4, 64, 0], [3, 64, 0], [-4, 64, 0]]
        )
        .is_empty()
    );
    assert_eq!(
        service.explosions[0],
        "00:00:59 | CREEPER | world 4,65,-1 | 候选方块 3 | 受保护 2 | 已取消整批方块破坏 | 首个命中 world 3,64,0",
    );
    let outside = [[4, 64, 0], [5, 64, 0]];
    assert_eq!(blast(&mut service, overworld, &outside), outside);
    service
        .index
        .areas
        .get_mut(&OWNER)
        .unwrap()
        .flags
        .insert(Flag::Explosion, true);
    let inside = [[1, 64, 0], [2, 64, 0]];
    assert_eq!(blast(&mut service, overworld, &inside), inside);
    assert!(blast(&mut service, overworld, &[[1, 64, 0], [0, 64, 0]]).is_empty());
    assert!(service.explosions[0].ends_with("首个命中 world 0,64,0"));

    for _ in 0..20 {
        assert_eq!(blast(&mut service, "minecraft:the_nether", &inside), inside);
    }
    assert_eq!(service.explosions.len(), 10);
    assert_eq!(
        service.explosions[0],
        "00:00:59 | CREEPER | world_nether 4,65,-1 | 候选方块 2 | 受保护 0 | 未命中保护范围",
    );
}

#[test]
fn paper_blast_filters_at_high_priority_and_reports_only_the_block_phase() {
    use crate::model::Point;
    use mod_api::{
        ExplosionBlocksEvent, Flow, Hooks, ModEntry, ServerHost,
        __private::ExplosionBlocksCall,
        testing::{FakeHost, with_dispatch},
    };
    use std::sync::{Arc, Mutex};

    const WORLD: &str = "minecraft:overworld";
    const CORE: Point = [0, 64, 0];
    const INSIDE: Point = [3, 64, 0];
    const OUTSIDE: Point = [4, 64, 0];
    const REWRITTEN: Point = [5, 64, 0];

    struct DefaultModifier;

    #[mod_api::__subscriptions]
    impl Hooks for DefaultModifier {
        fn explosion_blocks(
            &self,
            _: &mut dyn ServerHost,
            event: &mut ExplosionBlocksEvent<'_>,
        ) -> Flow {
            if event.blocks.as_slice() == [REWRITTEN] {
                *event.blocks = vec![INSIDE, OUTSIDE];
            }
            Flow::Continue
        }
    }

    struct LaterListener(Arc<Mutex<Vec<Vec<Point>>>>);

    #[mod_api::__subscriptions]
    impl Hooks for LaterListener {
        #[listener(priority = -200)]
        fn explosion_blocks(
            &self,
            _: &mut dyn ServerHost,
            event: &mut ExplosionBlocksEvent<'_>,
        ) -> Flow {
            if event.blocks.is_empty() {
                event.blocks.push(INSIDE);
            }
            self.0.lock().unwrap().push(event.blocks.clone());
            Flow::Continue
        }
    }

    struct CancelledObserver(Arc<Mutex<Vec<Vec<Point>>>>);

    #[mod_api::__subscriptions]
    impl Hooks for CancelledObserver {
        #[listener(priority = -300, receive_cancelled)]
        fn explosion_blocks(
            &self,
            _: &mut dyn ServerHost,
            event: &mut ExplosionBlocksEvent<'_>,
        ) -> Flow {
            if event.cancelled {
                self.0.lock().unwrap().push(event.blocks.clone());
            }
            Flow::Continue
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    let claims = plugin.service.clone();
    {
        let mut service = plugin.service();
        service.start(dir.path().into());
        let mut claim = area(1, CORE, 8);
        claim.flags.insert(Flag::Explosion, false);
        service.index.add(claim).unwrap();
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let mut host = FakeHost::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_cancelled = Arc::new(Mutex::new(Vec::new()));
    let mods = [
        ModEntry::new("observer", Box::new(LaterListener(seen.clone()))),
        ModEntry::new("modifier", Box::new(DefaultModifier)),
        ModEntry::new(
            "cancelled_observer",
            Box::new(CancelledObserver(seen_cancelled.clone())),
        ),
        ModEntry::new("purtmarsarea", Box::new(plugin)),
    ]
    .into();
    with_dispatch(mods, || {
        let mut legacy = vec![OUTSIDE, INSIDE];
        mod_api::dispatch_wind_burst(&mut host, WORLD, [4.0, 64.5, 0.5], &mut legacy);
        mod_api::dispatch_explosion_detonate(
            &mut host,
            WORLD,
            [4.0, 64.5, 0.5],
            None,
            &mut Vec::new(),
            &mut legacy,
        );
        assert_eq!(legacy, [OUTSIDE, INSIDE]);
        assert!(claims.lock().unwrap().explosions.is_empty());

        let mut emit = |positions: &[Point], already_cancelled| {
            let mut blocks = positions.to_vec();
            let mut cancel = already_cancelled;
            mod_api::dispatch_explosion_blocks(
                &mut host,
                ExplosionBlocksCall {
                    dimension: WORLD,
                    source_id: "minecraft:wind_charge",
                    entity_source: true,
                    origin: OUTSIDE,
                    local_second: 9 * 3_600,
                    blocks: &mut blocks,
                    cancel: &mut cancel,
                },
            );
            (cancel, blocks)
        };
        assert_eq!(emit(&[OUTSIDE], false), (false, vec![OUTSIDE]));
        assert_eq!(emit(&[OUTSIDE, INSIDE], false), (true, Vec::new()));
        assert_eq!(emit(&[REWRITTEN], false), (true, Vec::new()));
        assert_eq!(
            claims.lock().unwrap().explosions[0],
            "09:00 | WIND_CHARGE | world 4,64,0 | 候选方块 2 | 受保护 1 | 已取消整批方块破坏 | 首个命中 world 3,64,0",
        );
        claims
            .lock()
            .unwrap()
            .index
            .areas
            .get_mut(&OWNER)
            .unwrap()
            .flags
            .insert(Flag::Explosion, true);
        assert_eq!(
            emit(&[OUTSIDE, INSIDE], false),
            (false, vec![OUTSIDE, INSIDE])
        );
        assert_eq!(emit(&[OUTSIDE, CORE], false), (true, Vec::new()));
        assert_eq!(emit(&[CORE], true), (true, vec![CORE]));
        assert_eq!(
            *seen.lock().unwrap(),
            [vec![OUTSIDE], vec![OUTSIDE, INSIDE]]
        );
        assert_eq!(
            *seen_cancelled.lock().unwrap(),
            [Vec::new(), Vec::new(), Vec::new(), vec![CORE]]
        );
        let service = claims.lock().unwrap();
        assert_eq!(service.explosions.len(), 5);
        assert_eq!(
            service.explosions[0],
            "09:00 | WIND_CHARGE | world 4,64,0 | 候选方块 2 | 受保护 1 | 已取消整批方块破坏 | 首个命中 world 0,64,0",
        );
    });
}

#[test]
fn core_creation_enforces_world_height_limits_and_overlap() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    let owner = Actor {
        uuid: OWNER,
        name: "Owner".into(),
        operator: false,
        named: Default::default(),
    };
    assert!(
        service
            .validate_create(&owner, "minecraft:the_nether", [0, 64, 0], "0", 0..256)
            .is_err()
    );
    assert!(
        service
            .validate_create(&owner, "minecraft:overworld", [0, 1, 0], "0", 0..256)
            .is_err()
    );
    let a = service
        .validate_create(&owner, "minecraft:overworld", [0, 64, 0], "0", 0..256)
        .unwrap();
    assert_eq!(a.volumes[0].max, [3, 67, 3]);
    service.index.add(a).unwrap();
    assert!(
        service
            .validate_create(&owner, "minecraft:overworld", [7, 64, 0], "0", 0..256)
            .is_err()
    );
    assert!(
        service
            .validate_create(&owner, "minecraft:overworld", [8, 64, 0], "0", 0..256)
            .is_ok()
    );
}

#[test]
fn starter_crafts_with_a_chest_ring_and_existing_config_adds_the_exact_core() {
    let recipe: serde_yaml_ng::Value = serde_yaml_ng::from_slice(crate::STARTER_RECIPE).unwrap();
    let rows: Vec<_> = recipe["pattern"].as_sequence().unwrap().iter()
        .map(|row| row.as_str().unwrap()).collect();
    assert_eq!(rows, ["CCC", "CGC", "CCC"]);
    assert_eq!(recipe["key"]["C"].as_str(), Some("minecraft:chest"));
    assert_eq!(recipe["key"]["G"].as_str(), Some("minecraft:glass"));
    assert_eq!(recipe["result"]["components"]["minecraft:custom_data"]
        ["PublicBukkitValues"]["purtmarsarea:core"].as_str(), Some(crate::store::STARTER_CORE));

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.yml"), "Settings: {}\nCores:\n  '0':\n    dimensions: {x: 8, y: 8, z: 8}\n").unwrap();
    let config = Store::new(dir.path().into()).config().unwrap();
    let core = &config.cores[crate::store::STARTER_CORE];
    assert_eq!(Some(crate::cores::item_id(&core.item).as_str()), recipe["result"]["id"].as_str());
    assert_eq!(core.volume(crate::store::STARTER_CORE, [0, 64, 0], &config.settings).unwrap().sides(), [4; 3]);
    assert_eq!(config.cores["0"].volume("0", [0, 64, 0], &config.settings).unwrap().sides(), [8; 3]);
    assert_eq!(config.settings.max_expansion_side_length, 64);
}

#[test]
fn directional_expansion_respects_shared_horizontal_limit_and_all_dimension_height() {
    use ExpansionDirection::{Down, East, North, Up, West};
    let start = Volume::sized([0, 64, 0], [4; 3], "starter".into()).unwrap();
    let overworld = -64..320;
    let east = start.expanded(East, 64, overworld.clone()).unwrap();
    assert_eq!(east.sides(), [8, 4, 4]);
    assert_eq!((east.min, east.max), (start.min, [5, 65, 1]));
    let capped = east.expanded(West, 9, overworld.clone()).unwrap();
    assert_eq!(capped.sides(), [9, 4, 4]);
    assert!(capped.expanded(East, 9, overworld.clone()).is_err());
    assert!(capped.expanded(North, 9, overworld.clone()).is_ok());

    let mut tall = capped;
    for direction in [Up, Down] {
        while let Ok(next) = tall.expanded(direction, 9, overworld.clone()) {
            tall = next;
        }
    }
    assert_eq!((tall.min[1], tall.max[1], tall.sides()), (-64, 319, [9, 384, 4]));
    assert_eq!(tall.core_pos, start.core_pos);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().into());
    let mut index = AreaIndex::default();
    let mut saved = area(1, [0, 64, 0], 4);
    saved.volumes = vec![tall.clone()];
    index.add(saved).unwrap();
    store.save(&index).unwrap();
    assert_eq!(store.load().unwrap().areas[&OWNER].volumes[0], tall);
}

#[test]
fn legacy_import_is_deterministic_and_rejects_partial_import() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("legacy-save");
    fs::create_dir(&legacy).unwrap();
    fs::write(legacy.join("world.yml"), "0,64,0: {owner: Owner, size: {x: 8, y: 8, z: 8}, index: 0}\n5,64,0: {owner: Guest, size: {x: 8, y: 8, z: 8}, index: 0}\n").unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    assert!(service.import_legacy(&[]).is_err());
    assert!(service.index.areas.is_empty());
    fs::write(
        legacy.join("world.yml"),
        "0,64,0: {owner: Owner, size: {x: 8, y: 8, z: 8}, index: 0}\n",
    )
    .unwrap();
    assert_eq!(service.import_legacy(&[]).unwrap(), 1);
    assert_eq!(service.import_legacy(&[]).unwrap(), 0);
    assert_eq!(service.index.areas.len(), 1);
}

#[test]
fn paper_area_order_survives_both_yaml_schemas_and_ordinary_edits() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().into());
    let first = Uuid::from_u128(9);
    let second = Uuid::from_u128(2);
    let expected = [first, second];
    for (schema, bounds) in [
        (2, "rx: 2, ry: 2, rz: 2"),
        (3, "min-x: 0, min-y: 64, min-z: 0, max-x: 0, max-y: 64, max-z: 0"),
    ] {
        let mut yaml = format!("schema: {schema}\nareas:\n");
        for (id, world) in [(first, "world"), (second, "world_nether")] {
            yaml.push_str(&format!(
                "  {id}:\n    world: {world}\n    owner-name: Owner\n    volumes:\n    - {{x: 0, y: 64, z: 0, {bounds}}}\n"
            ));
        }
        fs::write(dir.path().join("areas.yml"), yaml).unwrap();
        let mut service = Service::default();
        service.start(dir.path().into());
        assert_eq!(service.index.areas.keys().copied().collect::<Vec<_>>(), expected);
        service
            .change(|index, _| {
                let area = index.areas.get_mut(&first).unwrap();
                area.name = "新名称".into();
                area.flags.insert(Flag::Build, false);
                Ok(())
            })
            .unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.areas.keys().copied().collect::<Vec<_>>(), expected);
        assert_eq!(loaded.areas[&first].name, "新名称");
        assert_eq!(loaded.at("world_nether", [0, 64, 0]).unwrap().id, second);
    }
}

#[test]
fn paper_area_order_appends_legacy_worlds_and_coordinates_in_their_archive_order() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("legacy-save");
    fs::create_dir(&legacy).unwrap();
    fs::write(
        legacy.join("world_nether.yml"),
        "90,64,0: {owner: NetherFirst, size: {x: 2, y: 2, z: 2}}\n\
         10,64,0: {owner: NetherSecond, size: {x: 2, y: 2, z: 2}}\n",
    )
    .unwrap();
    fs::write(
        legacy.join("world.yml"),
        "90,64,0: {owner: First, size: {x: 2, y: 2, z: 2}}\n\
         10,64,0: {owner: Second, size: {x: 2, y: 2, z: 2}}\n",
    )
    .unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    service.index.add(area(9, [40, 64, 0], 4)).unwrap();
    assert_eq!(service.import_legacy(&[]).unwrap(), 4);
    assert_eq!(service.import_legacy(&[]).unwrap(), 0);
    let loaded = Store::new(dir.path().into()).load().unwrap();
    let stored: Vec<_> = loaded.areas.values().map(|area| area.owner_name.as_str()).collect();
    assert_eq!(stored, ["Owner", "First", "Second", "NetherFirst", "NetherSecond"]);
}

#[test]
fn paper_area_order_reindexes_only_on_paper_core_removal() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    let mut first = area(1, [0, 64, 0], 4);
    first.volumes.push(Volume::sized([64, 64, 0], [4; 3], "0".into()).unwrap());
    service.index.add(first).unwrap();
    let second = Uuid::from_u128(2);
    service.index.add(area(2, [32, 64, 0], 4)).unwrap();
    let third = Uuid::from_u128(3);
    service.index.add(area(3, [96, 64, 0], 4)).unwrap();
    let owner = Actor {
        uuid: OWNER,
        name: "Owner".into(),
        operator: false,
        named: Default::default(),
    };
    let selection = crate::service::Expansion {
        area: OWNER,
        core: [0, 64, 0],
        direction: ExpansionDirection::East,
    };
    service
        .expand(&owner, "minecraft:overworld", -64..320, selection)
        .unwrap();
    let current = |service: &Service| service.index.areas.keys().copied().collect::<Vec<_>>();
    assert_eq!(current(&service), [OWNER, second, third]);
    assert_eq!(service.index.at("world", [5, 64, 0]).unwrap().id, OWNER);
    assert!(service.remove_core(OWNER, [0, 64, 0]).is_err());
    assert_eq!(current(&service), [OWNER, second, third]);
    service.remove_core(OWNER, [64, 64, 0]).unwrap();
    assert_eq!(current(&service), [second, third, OWNER]);
    assert!(service.index.at("world", [64, 64, 0]).is_none());
    assert_eq!(service.index.at("world", [5, 64, 0]).unwrap().id, OWNER);
    let loaded = Store::new(dir.path().into()).load().unwrap();
    assert_eq!(loaded.areas.keys().copied().collect::<Vec<_>>(), [second, third, OWNER]);
}

#[test]
fn reimport_validates_existing_records_before_merging_new_areas() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("legacy-save");
    fs::create_dir(&legacy).unwrap();
    let file = legacy.join("world.yml");
    let original = "50,64,0: {owner: Owner, size: {x: 8, y: 8, z: 8}}";
    let additional = "0,64,0: {owner: Guest, size: {x: 4, y: 4, z: 4}}";
    fs::write(&file, original).unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    assert_eq!(service.import_legacy(&[]).unwrap(), 1);
    let saved = fs::read(dir.path().join("areas.yml")).unwrap();
    for invalid in [
        original.replace("x: 8", "x: 129"),
        original.replace("Owner", "'  '"),
    ] {
        let input = format!("{additional}\n{invalid}\n");
        fs::write(&file, &input).unwrap();
        assert!(service.import_legacy(&[]).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), input);
        assert_eq!(fs::read(dir.path().join("areas.yml")).unwrap(), saved);
        assert!(service.index.at("world", [0, 64, 0]).is_none());
    }
    fs::write(
        &file,
        format!("{additional}\n{}", original.replace("Owner", "Changed")),
    )
    .unwrap();
    assert_eq!(service.import_legacy(&[]).unwrap(), 1);
    assert_eq!(
        service.index.at("world", [50, 64, 0]).unwrap().owner_name,
        "Owner"
    );
    assert_eq!(
        service.index.at("world", [0, 64, 0]).unwrap().owner_name,
        "Guest"
    );
}

#[test]
fn permission_nodes_separate_admin_bypass_and_world_placement() {
    let dir = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    service.index.add(area(1, [0, 64, 0], 8)).unwrap();
    let guest = Actor {
        uuid: GUEST,
        name: "Guest".into(),
        operator: false,
        named: Default::default(),
    };
    let settings = &mut service.config.as_mut().unwrap().settings;
    settings.permission_nodes.insert(
        GUEST,
        BTreeMap::from([
            ("PurtmarsArea.command.admin".into(), true),
            ("PurtmarsArea.bypass.world_nether".into(), true),
        ]),
    );
    assert!(guest.manages(settings, service.index.areas.get(&OWNER).unwrap()));
    assert!(!service.allowed(&guest, "minecraft:overworld", [0, 64, 0], Flag::Build));
    assert!(
        service
            .validate_create(&guest, "minecraft:the_nether", [0, 64, 0], "0", 0..256)
            .is_ok()
    );
    service
        .config
        .as_mut()
        .unwrap()
        .settings
        .permission_nodes
        .get_mut(&GUEST)
        .unwrap()
        .insert("PurtmarsArea.create".into(), false);
    assert!(
        service
            .validate_create(&guest, "minecraft:the_nether", [0, 64, 0], "0", 0..256)
            .is_err()
    );
}

#[test]
fn first_join_binds_legacy_owner_and_member_and_keeps_uuid_after_rename() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("legacy-save");
    fs::create_dir(&legacy).unwrap();
    fs::write(
        legacy.join("world.yml"),
        "0,64,0: {owner: Owner, size: {x: 8, y: 8, z: 8}, members: {Member: {build: true}}}\n",
    )
    .unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    service.import_legacy(&[(OWNER, "Owner".into())]).unwrap();
    service.remember(GUEST, "mEmBeR").unwrap();
    service.remember(GUEST, "RenamedMember").unwrap();
    service.remember(OWNER, "RenamedOwner").unwrap();

    let mut reopened = Service::default();
    reopened.start(dir.path().into());
    let area = reopened.index.at("world", [0, 64, 0]).unwrap();
    assert_eq!(area.owner, Some(OWNER));
    assert!(area.is_owner(OWNER, "RenamedOwner"));
    assert!(!area.is_owner(GUEST, "Owner"));
    assert!(area.allows(Flag::Build, GUEST, "RenamedMember", false));
    assert!(!area.members.contains_key("member"));
    assert_eq!(reopened.known_players["renamedmember"].0, GUEST);
    assert!(!reopened.known_players.contains_key("member"));
}

#[test]
fn verified_cache_seeds_once_and_does_not_restore_renamed_players() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("verified-players.json"),
        format!(r#"{{"owner":["{OWNER}","Owner"]}}"#),
    )
    .unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    assert_eq!(service.known_players["owner"].0, OWNER);
    service.remember(OWNER, "NewOwner").unwrap();
    service.start(dir.path().into());
    assert!(!service.known_players.contains_key("owner"));
    assert_eq!(service.known_players["newowner"].0, OWNER);
}

#[test]
fn missing_primary_with_a_backup_locks_until_restored() {
    let dir = tempfile::tempdir().unwrap();
    let backup = dir.path().join("areas.yml.bak");
    fs::write(&backup, "schema: 3\nareas: {}\n").unwrap();
    let mut service = Service::default();
    service.start(dir.path().into());
    assert!(service.ready().is_err());
    assert!(!service.natural("minecraft:overworld", [10, 64, 10], Flag::Build));
    assert!(service.save().is_err());
    assert!(!dir.path().join("areas.yml").exists());
    fs::copy(&backup, dir.path().join("areas.yml")).unwrap();
    service.reload(|_| Ok(())).unwrap();
    assert!(service.ready().is_ok());
}

#[test]
fn host_clock_rate_limits_notices_independently_of_tick_rate() {
    let mut service = Service::default();
    let claim = area(7, [1, 64, 1], 4);
    let id = claim.id;
    service.index.add(claim).unwrap();
    assert!(service.denial(GUEST, Flag::Build).is_some());
    assert!(service.occupation(GUEST, id).is_some());
    service.clock_millis = 999;
    assert!(service.denial(GUEST, Flag::Build).is_none());
    service.clock_millis = 1000;
    assert!(service.denial(GUEST, Flag::Build).is_none());
    service.clock_millis = 1001;
    assert!(service.denial(GUEST, Flag::Build).is_some());
    assert_eq!(service.denials[&Flag::Build], 4);
    assert!(service.occupation(GUEST, id).is_none());
    service.clock_millis = 2000;
    assert!(service.occupation(GUEST, id).is_some());
}

#[test]
fn default_boundary_particles_wait_two_paper_scheduler_runs() {
    let data = tempfile::tempdir().unwrap();
    let mut service = Service::default();
    service.start(data.path().into());
    assert!(!service.boundary_draw_due());
    let mut draws = Vec::new();
    for tick in 1..=85 {
        service.ticks = tick;
        if service.boundary_draw_due() {
            draws.push(tick);
        }
    }
    assert_eq!(draws, [40, 80]);
}

#[test]
fn boundary_particle_reload_keeps_healthy_seconds_and_restart_resets_them() {
    let data = tempfile::tempdir().unwrap();
    let config = data.path().join("config.yml");
    let mut service = Service::default();
    service.start(data.path().into());
    let original = fs::read_to_string(&config).unwrap();
    let draws_through = |service: &mut Service, through: u64| {
        (service.ticks + 1..=through)
            .filter(|tick| {
                service.ticks = *tick;
                service.boundary_draw_due()
            })
            .collect::<Vec<_>>()
    };

    // One healthy second, followed by an unsuccessful reload and two locked seconds.
    assert!(draws_through(&mut service, 20).is_empty());
    fs::write(&config, "Settings: [").unwrap();
    assert!(service.reload(|_| Ok(())).is_err());
    assert!(draws_through(&mut service, 60).is_empty());

    // The new period applies on the next scheduled tick and retains the healthy time.
    fs::write(&config, original.replace("Period: 2", "Period: 3")).unwrap();
    service.reload(|_| Ok(())).unwrap();
    assert_eq!(draws_through(&mut service, 100), [100]);

    service.start(data.path().into());
    assert_eq!(draws_through(&mut service, 65), [60]);

    // Paper clamps nonpositive periods to one scheduled second.
    fs::write(&config, original.replace("Period: 2", "Period: -1")).unwrap();
    service.reload(|_| Ok(())).unwrap();
    assert_eq!(draws_through(&mut service, 105), [80, 100]);
}

#[test]
fn paper_numeric_settings_keep_valid_claims_available_and_enforce_signed_limits() {
    let data = tempfile::tempdir().unwrap();
    let config = data.path().join("config.yml");
    let mut service = Service::default();
    service.start(data.path().into());
    let original = fs::read_to_string(&config).unwrap();
    let claim = area(12, [0, 64, 0], 4);
    let volume = claim.volumes[0].clone();
    let id = claim.id;
    service.index.add(claim).unwrap();
    service.store.as_ref().unwrap().save(&service.index).unwrap();
    service.remember(GUEST, "Guest").unwrap();
    let user = Actor {
        uuid: OWNER,
        name: "Owner".into(),
        operator: false,
        named: Default::default(),
    };
    let customized = original
        .replace("MemberInputTimeout: 60", "MemberInputTimeout: -9")
        .replace("AreaLimit: 10", "AreaLimit: -1")
        .replace("MemberLimit: 100", "MemberLimit: 4294967296")
        .replace("Period: 2", "Period: 3.75")
        .replace("Budget: 500", "Budget: -5")
        .replace("MaxSideLength: 256", "MaxSideLength: '12'");
    fs::write(&config, customized).unwrap();
    service.reload(|_| Ok(())).unwrap();
    let settings = &service.ready().unwrap().settings;
    assert_eq!(settings.max_side_length, 256);
    assert_eq!(settings.particle.period, 3);
    assert_eq!(settings.member_input_timeout.clamp(5, 300), 5);
    let particles = crate::presentation::boundary_points(
        std::iter::once(&volume),
        [0.0, 64.0, 0.0],
        &settings.particle,
    );
    assert!(particles.is_empty());
    assert_eq!(
        service
            .validate_create(&user, "minecraft:overworld", [64, 64, 0], "starter", -64..320)
            .unwrap_err(),
        "领地数量达到上限",
    );
    let host = entity_interaction_host::TestHost::default();
    assert_eq!(
        service.add_member(&host, id, &user, "Guest").unwrap_err(),
        "成员达到上限"
    );
    assert!(service.index.areas[&id].members.is_empty());
}

#[test]
fn boundary_particles_keep_paper_edges_range_and_budget() {
    let v = Volume::sized([0, 64, 0], [8; 3], "0".into()).unwrap();
    let settings = crate::store::Particle {
        period: 2,
        distance: 2.0,
        range: 50.0,
        budget: 2,
    };
    assert_eq!(
        crate::presentation::boundary_points([&v].into_iter(), [0.0, 64.0, 0.0], &settings),
        vec![[-4.0, 60.0, -4.0], [-2.0, 60.0, -4.0]]
    );
    assert!(
        crate::presentation::boundary_points([&v].into_iter(), [100.0, 64.0, 0.0], &settings)
            .is_empty()
    );
    let tall = Volume::new([0, 64, 0], [-2, -64, -2], [1, 319, 1], "starter".into()).unwrap();
    assert!(!crate::presentation::boundary_points([&tall].into_iter(), [0.0, 300.0, 0.0], &settings).is_empty());
}

mod named_policy {
    use super::{GUEST, entity_interaction_host::TestHost};
    use crate::permissions::{self, ADMIN, BYPASS, CREATE};
    use mod_api::{NodeDefault, PermissionError, PermissionNode, PermissionRead, PermissionValue};
    use std::collections::BTreeMap;

    pub(super) struct Policy {
        rules: BTreeMap<PermissionNode, NodeDefault>,
        custom: bool,
    }

    impl Policy {
        pub(super) fn answer(
            &self,
            node: &PermissionNode,
            uuid: u128,
        ) -> Result<PermissionRead, PermissionError> {
            let default = self.rules.get(node).ok_or(PermissionError::Unregistered)?;
            let guest = uuid == GUEST.as_u128();
            let builtin = matches!(default, NodeDefault::Level(mod_api::PermissionLevel::All));
            let grant = if self.custom {
                match node.name.as_str() {
                    ADMIN if guest => return Err(PermissionError::HandlerFailed),
                    BYPASS => guest,
                    CREATE => !guest,
                    "purtmarsarea.bypass.world_nether" => true,
                    _ => builtin,
                }
            } else {
                builtin
            };
            Ok(PermissionRead {
                value: PermissionValue::Boolean(grant),
                builtin: !self.custom,
            })
        }
    }

    pub(super) fn attach(host: &mut TestHost, plugin: &crate::Mod, policy: Option<&str>) {
        let service = plugin.service();
        let settings = &service.config.as_ref().unwrap().settings;
        let mut declarations = Vec::new();
        permissions::register_worlds(
            plugin,
            settings,
            [
                "minecraft:overworld",
                "minecraft:the_nether",
                "pack:sky/islands",
            ],
            &mut declarations,
        );
        let mut rules = BTreeMap::new();
        for entry in declarations {
            assert!(mod_api::check_node_name(&entry.node.name).is_ok());
            assert!(rules.insert(entry.node, entry.default).is_none());
        }
        assert!(
            rules
                .keys()
                .any(|node| node.name.starts_with("purtmarsarea.world_key."))
        );
        host.permissions = Some(Policy {
            rules,
            custom: policy == Some("test.policy"),
        });
    }
}

#[test]
fn named_policy_controls_the_command_tree_execution_protection_and_creation() {
    use crate::permissions;
    use entity_interaction_host::TestHost;
    use mod_api::{
        CommandInvocation, CommandSource, DimensionKey, PermissionLevel,
        PlayerCommandLiteralsSentEvent, RunModCommandEvent, Suggestion, TabCompleteEvent,
        prelude::PlayersHost, testing::FakeHost,
    };
    use named_policy::attach;

    fn hidden(plugin: &crate::Mod, host: &TestHost, player: u128, permission: u8) -> Vec<String> {
        let mut literals = Vec::new();
        crate::commands::hide_literals(
            plugin,
            host,
            &mut PlayerCommandLiteralsSentEvent {
                player,
                permission,
                name: "Guest",
                hidden_literals: &mut literals,
            },
        );
        literals
    }

    fn completions(plugin: &crate::Mod, host: &TestHost) -> Vec<String> {
        let mut suggestions = vec![
            Suggestion::new((3, 3), "status"),
            Suggestion::new((3, 3), "settings"),
            Suggestion::new((3, 3), "help"),
        ];
        crate::commands::complete(
            plugin,
            host,
            &mut TabCompleteEvent {
                player: GUEST.as_u128(),
                name: "Guest",
                command: "pa ",
                range: [3, 3],
                suggestions: &mut suggestions,
            },
        );
        suggestions
            .into_iter()
            .map(|suggestion| suggestion.text)
            .collect()
    }

    fn admin_command(plugin: &crate::Mod, host: &mut TestHost, action: &str) -> Result<Vec<mod_api::Text>, String> {
        let player = host.player(GUEST.as_u128()).unwrap();
        let source = CommandSource::Player {
            player,
            permission: PermissionLevel::All,
        };
        let command = CommandInvocation::new(
            vec!["pa".into(), action.into()],
            Vec::new(),
            DimensionKey::OVERWORLD,
            [0.; 3],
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

    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let path = tempfile::tempdir().unwrap();
    let plugin = crate::Mod::default();
    {
        let mut service = plugin.service();
        service.start(path.path().into());
        service.index.add(area(1, [0, 64, 0], 8)).unwrap();
        let settings = &mut service.config.as_mut().unwrap().settings;
        settings.permission_nodes.insert(
            GUEST,
            BTreeMap::from([
                ("PurtmarsArea.command.admin".into(), true),
                ("PURTMARSAREA.BYPASS.world_NETHER".into(), true),
            ]),
        );
    }
    let mut host = TestHost {
        fake: FakeHost::new(),
        position: [0.0, 64.0, 0.0],
        ..Default::default()
    };

    attach(&mut host, &plugin, None);
    assert!(!hidden(&plugin, &host, 20, 4).contains(&"pa status".into()));
    assert!(hidden(&plugin, &host, 20, 0).contains(&"pa status".into()));
    assert!(!hidden(&plugin, &host, GUEST.as_u128(), 0).contains(&"pa status".into()));

    host.fake.join(GUEST.as_u128(), 12).name = "Guest".into();
    host.fake.join(OWNER.as_u128(), 11).name = "Owner".into();
    let guest = host.player(GUEST.as_u128()).unwrap();
    let owner = host.player(OWNER.as_u128()).unwrap();
    assert_eq!(completions(&plugin, &host), ["status", "settings", "help"]);
    for action in ["status", "settings"] {
        assert!(admin_command(&plugin, &mut host, action).is_ok());
    }
    assert_eq!(
        plugin.check(
            &mut host,
            guest,
            "minecraft:overworld",
            [0, 64, 0],
            Flag::Build
        ),
        mod_api::Flow::Cancel
    );
    let guest_create =
        permissions::creation_actor(&plugin, &host, guest, "minecraft:the_nether").unwrap();
    assert!(
        plugin
            .service()
            .validate_create(
                &guest_create,
                "minecraft:the_nether",
                [0, 64, 0],
                "0",
                0..256
            )
            .is_ok()
    );

    attach(&mut host, &plugin, Some("test.policy"));
    assert!(hidden(&plugin, &host, GUEST.as_u128(), 4).contains(&"pa status".into()));
    assert_eq!(completions(&plugin, &host), ["help"]);
    for action in ["status", "settings"] {
        assert_eq!(admin_command(&plugin, &mut host, action).unwrap_err(), "需要管理员权限");
        for root in ["pa", "area", "purtmarsarea"] {
            assert!(hidden(&plugin, &host, GUEST.as_u128(), 4).contains(&format!("{root} {action}")));
        }
    }
    assert_eq!(
        plugin.check(
            &mut host,
            guest,
            "minecraft:overworld",
            [0, 64, 0],
            Flag::Build
        ),
        mod_api::Flow::Continue
    );
    let guest_create =
        permissions::creation_actor(&plugin, &host, guest, "minecraft:the_nether").unwrap();
    assert_eq!(
        plugin
            .service()
            .validate_create(
                &guest_create,
                "minecraft:the_nether",
                [0, 64, 0],
                "0",
                0..256
            )
            .err()
            .as_deref(),
        Some("没有创建领地的权限"),
    );
    let owner_create =
        permissions::creation_actor(&plugin, &host, owner, "minecraft:the_nether").unwrap();
    assert!(
        plugin
            .service()
            .validate_create(
                &owner_create,
                "minecraft:the_nether",
                [0, 64, 0],
                "0",
                0..256
            )
            .is_ok()
    );
}

#[test]
fn native_build_embeds_the_same_defaults_as_the_editable_package() {
    assert_eq!(
        crate::defaults::DEFAULT_CONFIG.as_bytes(),
        include_bytes!("../data/purtmarsarea/config.yml").as_slice()
    );
    assert_eq!(
        crate::STARTER_RECIPE,
        include_bytes!("../data/purtmarsarea/starter_recipe.json").as_slice()
    );
}

#[test]
fn periodic_particles_use_horizontal_radii_and_viewer_height_before_spending_budget() {
    use crate::presentation::{boundary_points, scheduled_boundary_points};
    let settings = crate::store::Particle { range: 5.0, distance: 1.0, budget: 1, period: 1 };
    let tall = Volume::new([0, 64, 0], [-2, -64, -2], [1, 319, 1], "starter".into()).unwrap();
    let viewer = [0.0, 300.0, 0.0];
    // An explicit expansion preview can still show edges near the viewer.
    assert_eq!(boundary_points([&tall].into_iter(), viewer, &settings).len(), 1);
    assert!(scheduled_boundary_points([&tall].into_iter(), viewer, &settings).is_empty());
    let local = Volume::sized([0, 300, 0], [4; 3], "starter".into()).unwrap();
    let visible = scheduled_boundary_points([&tall, &local].into_iter(), viewer, &settings);
    assert_eq!(visible, vec![[-2.0, 298.0, -2.0]]);
    // At the exact outer limit the positive, longer Z edge is still visible.
    let extended = Volume::new([4, 64, 0], [3, 63, -1], [5, 65, 9], "starter".into()).unwrap();
    let at = |z| scheduled_boundary_points([&extended].into_iter(), [4.0, 64.0, z], &settings);
    assert_eq!(at(14.0).len(), 1);
    assert!(at(14.01).is_empty());
}
