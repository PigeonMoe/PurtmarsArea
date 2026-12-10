use crate::{Mod, actor, data_path, service::Actor, store::Store};
use mod_api::{
    PermissionContextKey, PermissionContexts, PermissionNode, PermissionNodeRegistration,
    PermissionTarget, PlayerRef, ServerHost,
};
use std::collections::BTreeSet;
use uuid::Uuid;

pub const ADMIN: &str = "purtmarsarea.command.admin";
pub const BYPASS: &str = "purtmarsarea.bypass";
pub const CREATE: &str = "purtmarsarea.create";
const WORLD_PREFIX: &str = "purtmarsarea.bypass.";
// The tree is first built before the joining player has an online handle.
const JOIN_LEVEL: PermissionContextKey<i64> =
    PermissionContextKey::new("purtmarsarea.join_operator_level");

#[derive(Default)]
pub struct Resolved {
    pub admin: Option<bool>,
    pub bypass: Option<bool>,
    pub create: Option<bool>,
    pub world: Option<(String, bool)>,
}

pub fn world_node(world: &str) -> String {
    format!("{WORLD_PREFIX}{}", world.to_lowercase())
}

pub fn register(
    modification: &Mod,
    host: &dyn ServerHost,
    nodes: &mut Vec<PermissionNodeRegistration>,
) {
    let settings = Store::new(data_path())
        .config()
        .map(|config| config.settings)
        .unwrap_or_default();
    let levels = host.levels().list_levels();
    register_worlds(
        modification,
        &settings,
        levels.into_iter().map(|level| level.dimension_id()),
        nodes,
    );
}

pub(super) fn register_worlds<'a>(
    modification: &Mod,
    settings: &crate::store::Settings,
    dimensions: impl IntoIterator<Item = &'a str>,
    nodes: &mut Vec<PermissionNodeRegistration>,
) {
    declare(modification, ADMIN.into(), nodes);
    declare(modification, BYPASS.into(), nodes);
    declare(modification, CREATE.into(), nodes);

    let configured_worlds = settings
        .world_aliases
        .values()
        .chain(settings.enable_world.iter())
        .chain(settings.claim_world.keys())
        .map(|world| world_node(world));
    let live_worlds = dimensions
        .into_iter()
        .map(|dimension| world_node(settings.world(dimension)));
    let explicit_nodes = settings.permission_nodes.values().flat_map(|entries| {
        entries
            .keys()
            .map(|node| node.to_lowercase())
            .filter(|node| node.starts_with(WORLD_PREFIX))
    });
    for name in configured_worlds
        .chain(live_worlds)
        .chain(explicit_nodes)
        .collect::<BTreeSet<_>>()
    {
        if !name.split('.').any(str::is_empty)
            && !name.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            declare(modification, name, nodes);
        }
    }
}

fn declare(modification: &Mod, name: String, nodes: &mut Vec<PermissionNodeRegistration>) {
    let service = modification.service.clone();
    let contexts = (name == ADMIN).then(|| JOIN_LEVEL.key());
    nodes.push(PermissionNodeRegistration::new(
        &PermissionNode::<bool>::owned(name.clone()),
        contexts,
        move |host, player, uuid, contexts| {
            let op = player
                .and_then(|player| player.permission_level(host).map(i64::from))
                .or_else(|| contexts.get(&JOIN_LEVEL).copied())
                .is_some_and(|level| level > 0);
            let default = name == CREATE || op;
            let service = service.lock().unwrap_or_else(|poison| poison.into_inner());
            Ok(service.config.as_ref().map_or(default, |config| {
                config
                    .settings
                    .permission(Uuid::from_u128(uuid), &name, default)
            }))
        },
    ));
}

fn query(host: &dyn ServerHost, node: PermissionNode<bool>, player: PlayerRef) -> bool {
    matches!(
        node.query(
            host,
            PermissionTarget::Online(player),
            &PermissionContexts::default()
        ),
        Ok(true)
    )
}

pub fn command_tree_admin(host: &dyn ServerHost, uuid: u128, level: u8) -> bool {
    let mut contexts = PermissionContexts::default();
    contexts.insert(&JOIN_LEVEL, i64::from(level));
    matches!(
        PermissionNode::<bool>::new(ADMIN).query(host, PermissionTarget::Uuid(uuid), &contexts),
        Ok(true)
    )
}

pub fn admin_actor(host: &dyn ServerHost, player: PlayerRef) -> Option<Actor> {
    let mut actor = actor(host, player)?;
    actor.named.admin = Some(query(host, PermissionNode::new(ADMIN), player));
    Some(actor)
}

pub fn bypass_actor(host: &dyn ServerHost, player: PlayerRef) -> Option<Actor> {
    let mut actor = actor(host, player)?;
    actor.named.bypass = Some(query(host, PermissionNode::new(BYPASS), player));
    Some(actor)
}

pub fn creation_actor(
    modification: &Mod,
    host: &dyn ServerHost,
    player: PlayerRef,
    dimension: &str,
) -> Option<Actor> {
    let mut actor = actor(host, player)?;
    let (world, enabled) = {
        let service = modification.service();
        let world = service.world(dimension);
        let enabled = service
            .config
            .as_ref()
            .is_some_and(|config| config.settings.enable_world.contains(world));
        (world.to_owned(), enabled)
    };
    actor.named.create = Some(query(host, PermissionNode::new(CREATE), player));
    if actor.named.create == Some(true) {
        if !enabled {
            let allowed = query(host, PermissionNode::owned(world_node(&world)), player);
            actor.named.world = Some((world, allowed));
            if !allowed {
                return Some(actor);
            }
        }
        actor.named.admin = Some(query(host, PermissionNode::new(ADMIN), player));
    }
    Some(actor)
}
