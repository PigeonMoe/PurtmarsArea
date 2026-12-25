use crate::{Mod, actor, service::Actor, store::Store};
use mod_api::{
    Host, NodeDefault, PermissionContext, PermissionDeclaration as PermissionNodeRegistration,
    PermissionError, PermissionLevel, PermissionNode, PermissionRead, PermissionValue,
    PermissionValueType, PlayerRef, ServerHost,
};
use std::collections::BTreeSet;
use uuid::Uuid;

pub const ADMIN: &str = "purtmarsarea.command.admin";
pub const BYPASS: &str = "purtmarsarea.bypass";
pub const CREATE: &str = "purtmarsarea.create";
const WORLD_PREFIX: &str = "purtmarsarea.bypass.";
// The tree is first built before the joining player has an online handle.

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
    let settings = Store::server(host)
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
    // Permissions are collected before the archive is loaded. Both names
    // may be needed, but only the bound world is queried during placement.
    let implicit_worlds = settings
        .implicit_worlds()
        .flat_map(|(id, paper)| [world_node(id), world_node(paper)]);
    let live_worlds = dimensions
        .into_iter()
        .filter(|id| !settings.world_aliases.contains_key(*id))
        .map(world_node);
    let explicit_nodes = settings.permission_nodes.values().flat_map(|entries| {
        entries
            .keys()
            .map(|node| node.to_lowercase())
            .filter(|node| node.starts_with(WORLD_PREFIX))
    });
    for name in configured_worlds
        .chain(implicit_worlds)
        .chain(live_worlds)
        .chain(explicit_nodes)
        .collect::<BTreeSet<_>>()
    {
        // Legacy world names may contain spaces or consecutive dots.
        // server_node encodes them into a separate valid ASCII namespace.
        if name
            .strip_prefix(WORLD_PREFIX)
            .is_some_and(|world| !world.trim().is_empty() && !world.chars().any(char::is_control))
        {
            declare(modification, name, nodes);
        }
    }
}

// The native registry uses ASCII segments. Preserve legacy configuration keys
// for worlds such as "pack:sky/islands" and expose a reversible, disjoint key
// to the server when that name cannot be registered literally.
fn server_node(name: &str) -> Option<PermissionNode> {
    let key = if mod_api::check_node_name(name).is_ok() {
        name.to_owned()
    } else {
        use std::fmt::Write;
        let mut encoded = String::from("purtmarsarea.world_key.");
        for byte in name.strip_prefix(WORLD_PREFIX)?.bytes() {
            write!(encoded, "{byte:02x}").ok()?;
        }
        mod_api::check_node_name(&encoded).ok()?;
        encoded
    };
    Some(PermissionNode::new(key, PermissionValueType::Boolean))
}

fn declare(_: &Mod, name: String, nodes: &mut Vec<PermissionNodeRegistration>) {
    if let Some(node) = server_node(&name) {
        let level = if name == CREATE {
            PermissionLevel::All
        } else {
            PermissionLevel::Moderators
        };
        nodes.push(PermissionNodeRegistration {
            node,
            default: NodeDefault::Level(level),
        });
    }
}

fn resolve(
    modification: &Mod,
    host: &dyn ServerHost,
    uuid: u128,
    name: &str,
    join: Option<u8>,
) -> bool {
    let Some(node) = server_node(name) else {
        return false;
    };
    let contexts = join.map(|level| {
        PermissionContext::new(
            "purtmarsarea.join_operator_level",
            PermissionValue::Integer(i64::from(level)),
        )
    });
    resolve_answer(
        modification,
        uuid,
        name,
        host.permission_query_read(&node, uuid, contexts.as_slice()),
        || {
            join.filter(|_| host.player(uuid).is_none())
                .map(|level| level > 0)
        },
    )
}

fn resolve_answer(
    modification: &Mod,
    uuid: u128,
    name: &str,
    answer: Result<PermissionRead, PermissionError>,
    offline_operator: impl FnOnce() -> Option<bool>,
) -> bool {
    let Ok(PermissionRead {
        value: PermissionValue::Boolean(granted),
        builtin,
    }) = answer
    else {
        return false;
    };
    // Per-player overrides are the plugin's default policy only. A custom
    // answer, missing node, stale handle or failed provider must take priority.
    if !builtin {
        return granted;
    }
    let fallback = offline_operator().unwrap_or(granted);
    let service = modification.service();
    service.config.as_ref().map_or(fallback, |config| {
        config
            .settings
            .permission(Uuid::from_u128(uuid), name, fallback)
    })
}

pub fn bypass_node() -> PermissionNode {
    PermissionNode::new(BYPASS, PermissionValueType::Boolean)
}

// Dispatch the selected policy before locking the area store. Even a failed
// policy is a resolved denial of bypass, never a request to try the local node.
pub fn event_bypass(
    modification: &Mod,
    uuid: u128,
    offline_operator: Option<bool>,
    query: impl FnOnce(&PermissionNode) -> Result<PermissionRead, PermissionError>,
) -> bool {
    let node = bypass_node();
    resolve_answer(modification, uuid, BYPASS, query(&node), || {
        offline_operator
    })
}

pub fn snapshot_actor(
    modification: &Mod,
    uuid: u128,
    name: &str,
    level: u8,
    query: impl FnOnce(&PermissionNode) -> Result<PermissionRead, PermissionError>,
) -> Actor {
    Actor {
        uuid: Uuid::from_u128(uuid),
        name: name.to_owned(),
        operator: level > 0,
        named: Resolved {
            bypass: Some(event_bypass(modification, uuid, None, query)),
            ..Default::default()
        },
    }
}

pub fn shared_bypass(
    modification: &Mod,
    host: &dyn Host,
    uuid: u128,
    offline_operator: Option<bool>,
) -> bool {
    event_bypass(modification, uuid, offline_operator, |node| {
        host.permission_query_shared(node, uuid, &[])
    })
}

pub fn shared_actor(modification: &Mod, host: &dyn Host, player: PlayerRef) -> Option<Actor> {
    let mut actor = actor(host, player)?;
    actor.named.bypass = Some(
        host.player(player.uuid()) == Some(player)
            && shared_bypass(modification, host, player.uuid(), None),
    );
    Some(actor)
}

fn query(modification: &Mod, host: &dyn ServerHost, name: &str, player: PlayerRef) -> bool {
    host.player(player.uuid()) == Some(player)
        && resolve(modification, host, player.uuid(), name, None)
}

pub fn command_tree_admin(
    modification: &Mod,
    host: &dyn ServerHost,
    uuid: u128,
    level: u8,
) -> bool {
    resolve(modification, host, uuid, ADMIN, Some(level))
}

pub fn admin_actor(modification: &Mod, host: &dyn ServerHost, player: PlayerRef) -> Option<Actor> {
    let mut actor = actor(host, player)?;
    actor.named.admin = Some(query(modification, host, ADMIN, player));
    Some(actor)
}

pub fn bypass_actor(modification: &Mod, host: &dyn ServerHost, player: PlayerRef) -> Option<Actor> {
    let mut actor = actor(host, player)?;
    actor.named.bypass = Some(query(modification, host, BYPASS, player));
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
    actor.named.create = Some(query(modification, host, CREATE, player));
    if actor.named.create == Some(true) {
        if !enabled {
            let allowed = query(modification, host, &world_node(&world), player);
            actor.named.world = Some((world, allowed));
            if !allowed {
                return Some(actor);
            }
        }
        actor.named.admin = Some(query(modification, host, ADMIN, player));
    }
    Some(actor)
}
