//! Input inventories accessed by Slimefun without opening a vanilla container.
use crate::{
    Mod,
    model::{Flag, Point},
    permissions,
};
use mod_api::{BlockKey, Host, LevelRef, Tag};

// Slimefun can tick a miner long after its owner clicked the blast furnace.
// Check the physical chest half, using the miner's dimension even if the
// player has since moved, disconnected or changed membership.
pub(super) fn miner_chest_allowed(plugin: &Mod, host: &dyn Host, payload: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Request<'a> {
        player: &'a str,
        dimension: &'a str,
        position: Point,
    }
    let Ok(request) = serde_json::from_str::<Request<'_>>(payload) else {
        return false;
    };
    let Ok(owner) = uuid::Uuid::parse_str(request.player) else {
        return false;
    };
    if mod_api::Identifier::parse_namespaced(request.dimension).is_none() {
        return false;
    }
    let name = host
        .player(owner.as_u128())
        .and_then(|player| player.name(host));
    let bypass = permissions::shared_bypass(plugin, host, owner.as_u128(), None);
    let service = plugin.service();
    if service.store.is_none() {
        return true;
    }
    let actor = service.device_actor(owner, name.as_deref(), false, Some(bypass));
    service.core(request.dimension, request.position).is_none()
        && service.allowed(&actor, request.dimension, request.position, Flag::Container)
}

pub(super) fn inputs(
    host: &dyn Host,
    level: LevelRef,
    pos: Point,
    block: BlockKey,
    material: &str,
    can_offer: bool,
) -> Vec<Point> {
    let at = |point| level.block(host, point).map(|key| key.id(host));
    if material == "minecraft:enchanting_table" {
        if !can_offer {
            return Vec::new();
        }
        let marked = |pos, expected: &str| {
            host.block_entity_identity(level, pos)
                .and_then(|entity| host.block_entity_saved_attachment(entity, "slimefun", "ancient_altar_device"))
                .is_some_and(|data| matches!(data.get(&"id".into()), Some(Tag::String(value)) if value.0.iter().copied().eq(expected.encode_utf16())))
        };
        return altar_inputs(pos, at, marked)
            .map(Vec::from)
            .unwrap_or_default();
    }
    let wooden_fence = || {
        host.block_in_tag(block, "minecraft:wooden_fences")
            .unwrap_or(material == "minecraft:oak_fence")
    };
    machine_input(pos, material, wooden_fence, at)
        .into_iter()
        .collect()
}

fn altar_inputs(
    [x, y, z]: Point,
    at: impl Fn(Point) -> Option<String>,
    marked: impl Fn(Point, &str) -> bool,
) -> Option<[Point; 8]> {
    // The altar and all eight pedestals must be installed devices. Vanilla
    // dispensers and partial rings cannot start a ritual.
    if !marked([x, y, z], "ANCIENT_ALTAR") {
        return None;
    }
    let offsets = [
        (2, -2),
        (3, 0),
        (2, 2),
        (0, 3),
        (-2, 2),
        (-3, 0),
        (-2, -2),
        (0, -3),
    ];
    let mut inputs = [[0; 3]; 8];
    for (point, (dx, dz)) in inputs.iter_mut().zip(offsets) {
        *point = [x.checked_add(dx)?, y, z.checked_add(dz)?];
        if at(*point).as_deref() != Some("minecraft:dispenser")
            || !marked(*point, "ANCIENT_PEDESTAL")
        {
            return None;
        }
    }
    Some(inputs)
}

fn machine_input(
    pos: Point,
    material: &str,
    wooden_fence: impl FnOnce() -> bool,
    at: impl Fn(Point) -> Option<String>,
) -> Option<Point> {
    let [x, y, z] = pos;
    let above = [x, y.checked_add(1)?, z];
    let below = [x, y.checked_sub(1)?, z];
    let is = |point, name: &str| at(point).as_deref() == Some(name);
    let pair = |center: Point, axis: usize, name: &str| {
        [-1, 1].into_iter().all(|sign| {
            let mut side = center;
            let Some(n) = side[axis].checked_add(sign) else {
                return false;
            };
            side[axis] = n;
            is(side, name)
        })
    };
    match material {
        "minecraft:crafting_table" => workbench_dispenser(pos, at),
        "minecraft:cauldron" => pressure_chamber(pos, at),
        "minecraft:anvil" => is(below, "minecraft:dispenser").then_some(below),
        "minecraft:blast_furnace" => {
            if !is(above, "minecraft:chest") {
                return None;
            }
            [0, 2]
                .into_iter()
                .any(|axis| {
                    pair(above, axis, "minecraft:piston")
                        && (pair(pos, axis, "minecraft:iron_block")
                            || pair(pos, axis, "minecraft:diamond_block"))
                })
                .then_some(above)
        }
        "minecraft:nether_brick_fence" if is(below, "minecraft:dispenser") => {
            let opposite = |name: &str| [0, 2].into_iter().any(|axis| pair(below, axis, name));
            (is(above, "minecraft:glass")
                || opposite("minecraft:piston")
                || opposite("minecraft:iron_bars")
                || (matches!(
                    at([x, y.checked_sub(2)?, z]).as_deref(),
                    Some("minecraft:fire" | "minecraft:soul_fire")
                ) && opposite("minecraft:nether_bricks")))
            .then_some(below)
        }
        _ if wooden_fence() => match at(below).as_deref() {
            Some("minecraft:dispenser") => Some(below),
            Some("minecraft:cauldron") if is(above, "minecraft:dispenser") => Some(above),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn workbench_dispenser(
    table: Point,
    at: impl Fn(Point) -> Option<String>,
) -> Option<Point> {
    let [x, y, z] = table;
    let mut first_dispenser = None;
    // Slimefun recognizes any rotated Magic Workbench and looks up its
    // inventory by the first horizontal dispenser in this order.
    for (dx, dz) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
        let dispenser = [x.saturating_add(dx), y, z.saturating_add(dz)];
        if at(dispenser).as_deref() != Some("minecraft:dispenser") {
            continue;
        }
        let inventory = *first_dispenser.get_or_insert(dispenser);
        let shelf = [x.saturating_sub(dx), y, z.saturating_sub(dz)];
        if at(shelf).as_deref() == Some("minecraft:bookshelf") {
            return Some(inventory);
        }
    }
    let under = [x, y.saturating_sub(1), z];
    (at(under).as_deref() == Some("minecraft:dispenser")).then_some(under)
}

pub(super) fn pressure_chamber(
    cauldron: Point,
    at: impl Fn(Point) -> Option<String>,
) -> Option<Point> {
    let [x, y, z] = cauldron;
    let middle = [x, y.saturating_add(1), z];
    let top = [x, y.saturating_add(2), z];
    if at(middle).as_deref() != Some("minecraft:glass")
        || at(top).as_deref() != Some("minecraft:dispenser")
    {
        return None;
    }
    [0, 2]
        .into_iter()
        .any(|axis| {
            [
                (cauldron, "minecraft:piston"),
                (middle, "minecraft:piston"),
                (top, "minecraft:smooth_stone_slab"),
            ]
            .into_iter()
            .all(|(pos, material)| {
                [-1, 1].into_iter().all(|side| {
                    let mut side_pos = pos;
                    side_pos[axis] = side_pos[axis].saturating_add(side);
                    at(side_pos).as_deref() == Some(material)
                })
            })
        })
        .then_some(top)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn only_an_installed_altar_and_eight_real_pedestals_reserve_the_ring() {
        let center = [12, 64, -7];
        let ring = [
            [14, 64, -9],
            [15, 64, -7],
            [14, 64, -5],
            [12, 64, -4],
            [10, 64, -5],
            [9, 64, -7],
            [10, 64, -9],
            [12, 64, -10],
        ];
        let installed = |skip, missing| {
            altar_inputs(
                center,
                |p| (ring.contains(&p) && Some(p) != missing).then(|| "minecraft:dispenser".into()),
                |p, id| {
                    Some(p) != skip
                        && match id {
                            "ANCIENT_ALTAR" => p == center,
                            "ANCIENT_PEDESTAL" => ring.contains(&p),
                            _ => false,
                        }
                },
            )
        };
        assert_eq!(installed(None, None), Some(ring));
        assert_eq!(installed(Some(center), None), None);
        for pedestal in ring {
            assert_eq!(installed(Some(pedestal), None), None);
            assert_eq!(installed(None, Some(pedestal)), None);
        }
    }

    const ORIGIN: Point = [0, 64, 0];
    const OVER: Point = [0, 65, 0];
    const UNDER: Point = [0, 63, 0];
    type Blocks = HashMap<Point, &'static str>;

    fn input(material: &str, blocks: &Blocks) -> Option<Point> {
        machine_input(
            ORIGIN,
            material,
            || material == "minecraft:oak_fence",
            |p| blocks.get(&p).map(|s| (*s).to_owned()),
        )
    }

    #[test]
    fn armor_forge_needs_an_undamaged_anvil_on_the_dispenser() {
        let blocks = Blocks::from([(UNDER, "minecraft:dispenser")]);
        assert_eq!(input("minecraft:anvil", &blocks), Some(UNDER));
        assert_eq!(input("minecraft:anvil", &Blocks::new()), None);
        assert_eq!(input("minecraft:chipped_anvil", &blocks), None);
        assert_eq!(input("minecraft:damaged_anvil", &blocks), None);
    }

    #[test]
    fn miner_requires_matching_supports_and_pistons_on_the_same_axis() {
        for material in ["minecraft:iron_block", "minecraft:diamond_block"] {
            for horizontal in [[1, 0], [0, 1]] {
                let [x, z] = horizontal;
                let mut blocks = Blocks::from([
                    (OVER, "minecraft:chest"),
                    ([x, 65, z], "minecraft:piston"),
                    ([-x, 65, -z], "minecraft:piston"),
                    ([x, 64, z], material),
                    ([-x, 64, -z], material),
                ]);
                assert_eq!(input("minecraft:blast_furnace", &blocks), Some(OVER));
                blocks.insert(
                    [-x, 64, -z],
                    if material == "minecraft:iron_block" {
                        "minecraft:diamond_block"
                    } else {
                        "minecraft:iron_block"
                    },
                );
                assert_eq!(input("minecraft:blast_furnace", &blocks), None);
                blocks.insert([-x, 64, -z], material);
                blocks.remove(&[x, 65, z]);
                blocks.insert([z, 65, x], "minecraft:piston");
                assert_eq!(input("minecraft:blast_furnace", &blocks), None);
            }
        }
    }

    #[test]
    fn fences_only_guard_the_inventory_of_a_complete_machine() {
        let nether = "minecraft:nether_brick_fence";
        let mut blocks = Blocks::from([(UNDER, "minecraft:dispenser")]);
        assert_eq!(input("minecraft:oak_fence", &blocks), Some(UNDER));
        assert_eq!(input(nether, &blocks), None);
        blocks.insert(OVER, "minecraft:glass");
        assert_eq!(input(nether, &blocks), Some(UNDER));
        blocks.remove(&OVER);
        for side in [
            "minecraft:piston",
            "minecraft:iron_bars",
            "minecraft:nether_bricks",
        ] {
            blocks.insert([-1, 63, 0], side);
            assert_eq!(input(nether, &blocks), None);
            blocks.insert([1, 63, 0], side);
            if side == "minecraft:nether_bricks" {
                assert_eq!(input(nether, &blocks), None);
                blocks.insert([0, 62, 0], "minecraft:soul_fire");
            }
            assert_eq!(input(nether, &blocks), Some(UNDER));
        }
        blocks.insert(UNDER, "minecraft:cauldron");
        blocks.insert(OVER, "minecraft:dispenser");
        assert_eq!(input("minecraft:oak_fence", &blocks), Some(OVER));
        assert_eq!(input(nether, &blocks), None);
    }
}
