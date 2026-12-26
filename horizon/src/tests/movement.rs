use super::{GUEST, OWNER, area, entity_interaction_host::TestHost, named_policy};
use crate::{Mod, area_events, model::Flag, service::Service};
use mod_api::{
    __private::{GuestBoatTickMovePreCall, RiddenVehicleMovePreCall},
    Hooks, Host, ModEntry, ServerModEvent,
    testing::{FakeHost, with_dispatch},
};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const WORLD: &str = "minecraft:overworld";
const VISITOR: Uuid = Uuid::from_u128(3);

fn pos(x: f64) -> [f64; 3] {
    [x, 64.0, 0.0]
}

fn rider_host() -> TestHost {
    let mut host = TestHost {
        fake: FakeHost::new(),
        ..Default::default()
    };
    for (id, player, name) in [
        (11, OWNER, "Owner"),
        (12, GUEST, "Guest"),
        (13, VISITOR, "Visitor"),
    ] {
        host.fake.join(player.as_u128(), id).name = name.into();
    }
    host
}

fn ridden(
    host: &TestHost,
    rider: Uuid,
    from: f64,
    to: f64,
    driver: Option<Uuid>,
    previous_move: Option<f64>,
) -> (bool, bool) {
    let mut cancel = false;
    let mut paper_rollback = false;
    mod_api::dispatch_ridden_vehicle_move_pre(
        host,
        RiddenVehicleMovePreCall {
            player: rider.as_u128(),
            vehicle: 99,
            dimension: WORLD,
            from: pos(from),
            to: pos(to),
            guest_driver: driver.map(|id| id.as_u128()),
            driver_move_from: previous_move.map(pos),
            paper_rollback: &mut paper_rollback,
            cancel: &mut cancel,
        },
    );
    (cancel, paper_rollback)
}

fn boat_tick(host: &TestHost, rider: Uuid, from: f64, to: f64) -> bool {
    let mut cancel = false;
    mod_api::dispatch_guest_boat_tick_move_pre(
        host,
        GuestBoatTickMovePreCall {
            player: rider.as_u128(),
            vehicle: 99,
            dimension: WORLD,
            from: pos(from),
            to: pos(to),
            cancel: &mut cancel,
        },
    );
    cancel
}

fn walk(host: &mut TestHost, player: Uuid, from: f64, to: f64) -> bool {
    let mut cancel = false;
    mod_api::dispatch_player_move(
        host,
        player.as_u128(),
        pos(from),
        [0.0; 2],
        pos(to),
        [0.0; 2],
        &mut cancel,
    );
    cancel
}

fn claims(dir: &std::path::Path) -> Mod {
    let plugin = Mod::default();
    {
        let mut service = plugin.service();
        service.start(dir.into());
        let mut first = area(1, [0, 64, 0], 8);
        first.flags.insert(Flag::Move, false);
        service.index.add(first).unwrap();
        service.index.add(area(2, [8, 64, 0], 8)).unwrap();
    }
    plugin
}

#[test]
fn a_vehicle_boundary_checks_each_players_access_to_the_destination() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = claims(dir.path());
    let service = plugin.service.clone();
    let mut host = rider_host();
    named_policy::attach(&mut host, &plugin, None);
    let mods = [ModEntry::new("purtmarsarea", Box::new(plugin))].into();
    with_dispatch(mods, || {
        for (rider, from, to, denied) in [
            (OWNER, -5., -4., false),
            (GUEST, -5., -4., true),
            (GUEST, 2., 3., false),
            (GUEST, 3., 4., false),
            (GUEST, 4., 3., true),
            (GUEST, -4., -5., false),
        ] {
            assert_eq!(ridden(&host, rider, from, to, None, None), (denied, denied));
        }
        assert_eq!(service.lock().unwrap().denials.get(&Flag::Move), Some(&2));
    });
}

#[test]
fn walking_driver_packets_and_hull_checks_follow_live_bypass_in_both_directions() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = claims(dir.path());
    plugin
        .service()
        .config
        .as_mut()
        .unwrap()
        .settings
        .permission_nodes
        .insert(VISITOR, [("PurtmarsArea.bypass".into(), true)].into());
    let mut builtin = rider_host();
    let mut managed = rider_host();
    named_policy::attach(&mut builtin, &plugin, None);
    named_policy::attach(&mut managed, &plugin, Some("test.policy"));
    let mods = [ModEntry::new("purtmarsarea", Box::new(plugin))].into();
    with_dispatch(mods, || {
        // The configured policy grants the guest and revokes the visitor's static bypass.
        for (host, guest_denied) in [(&mut builtin, true), (&mut managed, false)] {
            for (player, denied) in [(GUEST, guest_denied), (VISITOR, !guest_denied)] {
                assert_eq!(walk(host, player, 4., 3.), denied);
                assert_eq!(ridden(host, player, 4., 3., None, None), (denied, denied));
                assert_eq!(boat_tick(host, player, 4., 3.), denied);
                // Only the driver's qualifying movement uses PlayerMoveEvent inside one claim.
                assert_eq!(
                    ridden(host, player, 2., 3., Some(player), Some(2.)),
                    (denied, false)
                );
                assert_eq!(
                    ridden(host, player, 4., 3., Some(player), None),
                    (false, false)
                );
                assert_eq!(
                    ridden(host, player, 4., 3., Some(OWNER), Some(4.)),
                    (false, false)
                );
                assert!(!boat_tick(host, player, 2., 3.));
            }
        }
    });
}

#[test]
fn spread_players_checks_each_target_and_both_worlds_before_the_move() {
    use mod_api::prelude::PlayersHost;

    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = claims(dir.path());
    let service = plugin.service.clone();
    {
        let mut state = plugin.service();
        let mut nether = area(3, [8, 64, 0], 8);
        nether.world = "world_nether".into();
        nether.flags.insert(Flag::Teleport, false);
        state.index.add(nether).unwrap();
        state.index.areas[&Uuid::from_u128(1)]
            .flags
            .insert(Flag::Teleport, false);
    }
    let mut host = rider_host();
    host.fake.players.acting = Some(OWNER.as_u128());
    named_policy::attach(&mut host, &plugin, None);
    let mut managed = rider_host();
    named_policy::attach(&mut managed, &plugin, Some("test.policy"));
    let mods = [ModEntry::new("purtmarsarea", Box::new(plugin))].into();
    with_dispatch(mods, || {
        let spread = |host: &mut TestHost, player: Option<Uuid>, from, dimension: &str, to| {
            let uuid = player.map(|id| id.as_u128());
            let entity = uuid.map_or(99, |id| host.player(id).unwrap().entity().id());
            let mut target = pos(to);
            let mut cancel = false;
            mod_api::dispatch_spread_players_teleport(
                host,
                dimension,
                entity,
                uuid,
                pos(from),
                &mut target,
                &mut cancel,
            );
            assert_eq!(target, pos(to));
            cancel
        };
        let nether = "minecraft:the_nether";
        // The executor owns both claims. The player being spread does not.
        assert!(spread(&mut host, Some(GUEST), 0., nether, 16.));
        assert!(spread(&mut host, Some(GUEST), 16., nether, 8.));
        assert!(!spread(&mut host, Some(GUEST), 16., WORLD, 8.));
        assert!(!spread(&mut host, Some(OWNER), 0., nether, 8.));
        assert!(!spread(&mut host, None, 0., nether, 8.));
        assert!(!spread(&mut managed, Some(GUEST), 0., nether, 8.));
        assert_eq!(service.lock().unwrap().denials[&Flag::Teleport], 2);
        assert!(host.batches.is_empty());
    });
}

#[test]
fn spread_players_checks_the_rewritten_landing_and_skips_cancelled_targets() {
    struct Redirect;
    #[mod_api::__subscriptions]
    impl Hooks for Redirect {
        fn spread_players_teleport(
            &self,
            _: &mut dyn mod_api::ServerHost,
            event: &mut mod_api::SpreadPlayersTeleportEvent<'_>,
        ) -> mod_api::Flow {
            if event.target[0] == 12. {
                *event.target = pos(0.);
                return mod_api::Flow::Cancel;
            }
            event.target[0] = 8. - event.target[0];
            mod_api::Flow::Continue
        }
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = claims(dir.path());
    let service = plugin.service.clone();
    let mut host = rider_host();
    named_policy::attach(&mut host, &plugin, None);
    let mods = [
        ModEntry::new("purtmarsarea", Box::new(plugin)),
        ModEntry::new("redirect", Box::new(Redirect)),
    ]
    .into();
    with_dispatch(mods, || {
        for (entity, initial, final_x, denied) in [
            (12, 8., 0., true),
            (12, 0., 8., false),
            (12, 12., 0., true),
            (12, f64::INFINITY, f64::NEG_INFINITY, true),
            (11, 0., 8., true), // The entity no longer belongs to the selected player.
        ] {
            let mut target = pos(initial);
            let mut cancel = false;
            mod_api::dispatch_spread_players_teleport(
                &mut host,
                WORLD,
                entity,
                Some(GUEST.as_u128()),
                pos(16.),
                &mut target,
                &mut cancel,
            );
            assert_eq!((target, cancel), (pos(final_x), denied));
        }
        assert_eq!(service.lock().unwrap().denials[&Flag::Move], 1);
        assert!(host.batches.is_empty());
    });
}

#[test]
fn committed_crossings_notify_both_sides_synchronously_in_one_batch() {
    #[derive(Default)]
    struct Trace {
        events: Mutex<Vec<(String, String)>>,
    }
    struct Listener(Arc<Trace>, Arc<Mutex<Service>>);
    #[mod_api::__subscriptions]
    impl Hooks for Listener {
        fn mod_event(&self, _: &dyn Host, event: &ServerModEvent<'_>) {
            assert!(
                self.1.try_lock().is_ok(),
                "service locked across notification"
            );
            let json: serde_json::Value = serde_json::from_str(event.payload_json).unwrap();
            assert_eq!(json["player"]["uuid"], GUEST.to_string());
            assert_eq!(json["schema"], 1);
            self.0.events.lock().unwrap().push((
                event.topic.to_owned(),
                json["area"]["id"].as_str().unwrap().to_owned(),
            ));
        }
    }
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let dir = tempfile::tempdir().unwrap();
    let plugin = claims(dir.path());
    let service = plugin.service.clone();
    let mut host = rider_host();
    let trace = Arc::new(Trace::default());
    let mods = [
        ModEntry::new("purtmarsarea", Box::new(plugin)),
        ModEntry::new(
            "listener",
            Box::new(Listener(trace.clone(), service.clone())),
        ),
    ]
    .into();
    with_dispatch(mods, || {
        let commit = |host: &mut TestHost, from, to| {
            mod_api::dispatch_player_position_committed(
                host,
                GUEST.as_u128(),
                WORLD,
                pos(from),
                WORLD,
                pos(to),
            );
        };
        assert!(walk(&mut host, GUEST, 4., 3.));
        commit(&mut host, -6., -5.);
        commit(&mut host, 0., 1.);
        assert!(host.batches.is_empty());
        commit(&mut host, 3., 4.);
        assert_eq!(host.batches, [2]);
        let first = Uuid::from_u128(1);
        let second = Uuid::from_u128(2);
        assert_eq!(
            *trace.events.lock().unwrap(),
            [
                (area_events::LEAVE.to_owned(), first.to_string()),
                (area_events::ENTER.to_owned(), second.to_string()),
            ]
        );
        commit(&mut host, 11., 12.);
        commit(&mut host, 12., 11.);
        assert_eq!(host.batches, [2, 1, 1]);
        assert_eq!(
            &trace.events.lock().unwrap()[2..],
            &[
                (area_events::LEAVE.to_owned(), second.to_string()),
                (area_events::ENTER.to_owned(), second.to_string()),
            ]
        );
        // An oversized UTF-8 snapshot on either side must never leak the other half.
        service
            .lock()
            .unwrap()
            .index
            .areas
            .get_mut(&second)
            .unwrap()
            .welcome = "界".repeat(22_000);
        commit(&mut host, 3., 4.);
        commit(&mut host, 4., 3.);
        assert_eq!(host.batches, [2, 1, 1]);
        assert_eq!(trace.events.lock().unwrap().len(), 4);
    });
}
