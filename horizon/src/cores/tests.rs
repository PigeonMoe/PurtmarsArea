use super::*;
use crate::service::Actor;
use mod_api::{
    Backend, BackendRef, BlockFace, BlockState, BlockStateRecord, Host,
    prelude::{BlockStatesBackend, BlockStatesHost, ItemsHost, PlayersHost},
    testing::FakeHost,
};

// The SDK's fake item registry has real item keys. Its default block metadata
// is unavailable, so supply the two vanilla facts the plugin queries.
struct MaterialHost(FakeHost);

const BLOCKS: &[(&str, bool, bool)] = &[
    ("minecraft:white_stained_glass", true, false),
    ("minecraft:stone", true, false),
    ("minecraft:sand", true, true),
    ("minecraft:cobweb", false, false),
    ("minecraft:pointed_dripstone", true, true),
];

impl MaterialHost {
    fn new() -> Self {
        let mut host = FakeHost::new();
        let blocks = BLOCKS.iter().map(|(name, _, _)| *name);
        let others = ["minecraft:ghast_tear", "minecraft:stick", "minecraft:air"];
        host.registries
            .resolve_items(
                blocks
                    .chain(others)
                    .map(|name| Identifier::parse(name).unwrap()),
            )
            .unwrap();
        Self(host)
    }
}

impl Host for MaterialHost {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(mod_api::__private::parts_installation::backend_ref(self))
    }
}
impl ItemsHost for MaterialHost {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.0.item_key(id)
    }
}
impl BlockStatesHost for MaterialHost {
    fn block_state_id(&self, name: &str) -> Option<BlockState> {
        let slot = BLOCKS.iter().position(|(block, _, _)| *block == name)?;
        let block = mod_api::__private::parts_installation::block_key(slot as u32);
        Some(BlockStateRecord::new(block, 0).into())
    }
}
impl Backend for MaterialHost {}
impl BlockStatesBackend for MaterialHost {
    fn block_state_blocks_motion(&self, state: BlockState) -> Option<bool> {
        let index = mod_api::__private::parts_installation::block_key_slot(state.block());
        BLOCKS.get(index as usize).map(|(_, solid, _)| *solid)
    }
    fn block_state_is_fallable(&self, state: BlockState) -> Option<bool> {
        let index = mod_api::__private::parts_installation::block_key_slot(state.block());
        BLOCKS.get(index as usize).map(|(_, _, fallable)| *fallable)
    }
}
mod_api::impl_host_areas!(MaterialHost, except(block_states, items));
mod_api::impl_backend_areas!(MaterialHost, except(block_states));
impl ServerHost for MaterialHost {}
mod_api::impl_server_host_areas!(MaterialHost);

fn configured(material: &str, shiny: bool) -> Item {
    Item {
        material: material.into(),
        name: "&a自定义核心".into(),
        lore: vec!["&7原始描述".into(), "&e修补后&6可继续使用".into()],
        shiny,
    }
}

#[test]
fn intact_cores_require_registered_solid_non_falling_blocks_broken_items_only_need_an_item() {
    let host = MaterialHost::new();
    for name in ["STONE", "minecraft:white   stained GLASS"] {
        assert!(
            build(&host, &configured(name, false), "0", 1, false).is_ok(),
            "{name}"
        );
    }
    for name in ["SAND", "COBWEB", "POINTED_DRIPSTONE", "STICK"] {
        let item = configured(name, false);
        assert_eq!(
            build(&host, &item, "0", 1, false).unwrap_err(),
            "核心必须是不受重力影响的方块",
            "{name}"
        );
        assert!(build(&host, &item, "0", 1, true).is_ok(), "{name}");
    }
    for name in ["AIR", "CAVE_AIR", "VOID_AIR", "42", "MISSING_ITEM"] {
        for broken in [false, true] {
            assert!(
                build(&host, &configured(name, false), "0", 1, broken).is_err(),
                "{name}"
            );
        }
    }
}

#[test]
fn core_and_drop_use_real_unbreaking_with_only_the_enchantments_tooltip_hidden() {
    let host = MaterialHost::new();
    for broken in [false, true] {
        for shiny in [false, true] {
            let item = configured("STONE", shiny);
            let stack = build(&host, &item, "test", 1, broken).unwrap();
            let patch = stack.components().unwrap().as_nbt();
            assert_eq!(
                patch.get(&"minecraft:custom_name".into()),
                Some(&text(&item.name))
            );
            assert_eq!(
                patch.get(&"minecraft:lore".into()),
                Some(&Tag::List(
                    item.lore.iter().map(|line| text(line)).collect()
                ))
            );
            assert_eq!(
                patch.get(&"minecraft:enchantments".into()),
                shiny
                    .then(|| Tag::compound([("minecraft:unbreaking", Tag::Int(1))]))
                    .as_ref()
            );
            assert_eq!(
                patch.get(&"minecraft:tooltip_display".into()),
                shiny
                    .then(|| Tag::compound([(
                        "hidden_components",
                        Tag::List(vec![Tag::String("minecraft:enchantments".into())])
                    )]))
                    .as_ref()
            );
            assert!(!patch.contains_key(&"minecraft:enchantment_glint_override".into()));
            assert!(match marker(&stack) {
                Some(Marker::Core(id)) => !broken && id == "test",
                Some(Marker::Broken) => broken,
                None => false,
            });
        }
    }
    let recipe: serde_json::Value = serde_json::from_slice(crate::STARTER_RECIPE).unwrap();
    let components = &recipe["result"]["components"];
    assert_eq!(
        components["minecraft:enchantments"],
        serde_json::json!({"minecraft:unbreaking": 1})
    );
    assert_eq!(
        components["minecraft:tooltip_display"],
        serde_json::json!({"hidden_components":["minecraft:enchantments"]})
    );
    assert!(
        components
            .get("minecraft:enchantment_glint_override")
            .is_none()
    );
}

#[test]
fn bad_materials_lock_reload_and_an_old_marked_stack_places_after_the_config_changes() {
    let mut host = MaterialHost::new();
    let directory = tempfile::tempdir().unwrap();
    let write = |core, drop| {
        std::fs::write(directory.path().join("config.yml"), format!(
        "Settings: {{}}\nCores:\n  home:\n    dimensions: {{x: 4, y: 4, z: 4}}\n    material: {core}\n    drop: {{material: {drop}}}\n"
    )).unwrap()
    };
    let plugin = Mod::default();
    let mut service = plugin.service();
    write("STONE", "GHAST_TEAR");
    service.start_validated(directory.path().into(), |config| validate(&host, config));
    assert!(service.ready().is_ok());
    let item = &service.ready().unwrap().cores["home"].item;
    let mut previous = build(&host, item, "home", 1, false).unwrap();
    // Keep the Paper PDC and the legacy Horizon visual-only glint as issued.
    let mut patch = previous.components().unwrap().as_nbt().clone();
    patch.insert("minecraft:enchantment_glint_override".into(), Tag::Byte(1));
    previous.set_components(patch).unwrap();
    for (core, drop) in [("SAND", "GHAST_TEAR"), ("STONE", "AIR")] {
        write(core, drop);
        assert!(service.reload(|config| validate(&host, config)).is_err());
        assert!(service.ready().is_err());
        assert_eq!(
            service.config.as_ref().unwrap().cores["home"].item.material,
            "STONE"
        );
    }
    write("WHITE_STAINED_GLASS", "SAND");
    service.reload(|config| validate(&host, config)).unwrap();
    let owner = Actor {
        uuid: Uuid::from_u128(1),
        name: "Owner".into(),
        operator: false,
        named: Default::default(),
    };
    let pos = [1, 70, 2];
    let dimension = "minecraft:overworld";
    let pending = service
        .validate_create(&owner, dimension, pos, "home", -64..320)
        .unwrap();
    service.pending_placements.insert(owner.uuid, pending);
    drop(service);
    host.0.join(owner.uuid.as_u128(), 1);
    let placer = host.0.player(owner.uuid.as_u128());
    let state = host.block_state_id("minecraft:stone").unwrap();
    let notify = |host: &mut MaterialHost, dimension, pos| {
        let mut event = BlockItemPlacedEvent {
            stack: &previous,
            placer,
            pos,
            state,
            dimension,
            face: BlockFace::Up,
            click: [0.5; 3],
        };
        mod_api::Hooks::block_item_placed(&plugin, host, &mut event);
    };
    notify(&mut host, "minecraft:the_nether", pos);
    notify(&mut host, dimension, [9, 70, 2]);
    assert_eq!(plugin.service().pending_placements.len(), 1);
    assert!(plugin.service().index.areas.is_empty());
    notify(&mut host, dimension, pos);
    notify(&mut host, dimension, pos);
    let service = plugin.service();
    assert!(service.pending_placements.is_empty());
    assert_eq!(service.index.areas.len(), 1);
    assert_eq!(
        service.core(dimension, pos).unwrap().volumes[0].core,
        "home"
    );
    assert_eq!(
        service.store.as_ref().unwrap().load().unwrap().areas.len(),
        1
    );
}
