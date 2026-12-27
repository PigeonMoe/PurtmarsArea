use crate::cores::give_naturally;
use mod_api::{
    Backend, BackendMut, BackendMutRef, BackendRef, BlockState, Compound, Host, Identifier,
    ItemKey, ItemPlace, ItemResource, ItemStack, LevelRef, PlayerDataRefusal, PlayerRef,
    ServerHost, StackWriteError, Tag, Transaction, TransactionSeal, prelude::*, testing::FakeHost,
};

// Model the real host's two views of a mod item that is no longer registered.
// Player reads omit it, but insertion must still work around the occupied slot.
struct Inventory {
    game: FakeHost,
    hidden: Option<i32>,
    refuse_slot: Option<i32>,
    drops: Vec<ItemStack>,
    refuse_drop: bool,
    refuse_data: bool,
    refuse_removal: bool,
    placed: Option<BlockState>,
    reads: std::cell::Cell<usize>,
}

impl Host for Inventory {
    fn backend(&self) -> Option<BackendRef<'_>> {
        Some(mod_api::__private::parts_installation::backend_ref(self))
    }
}
impl ServerHost for Inventory {
    fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
        Some(mod_api::__private::parts_installation::backend_mut_ref(
            self,
        ))
    }
}
impl Backend for Inventory {}
impl BackendMut for Inventory {}
impl PlayersClientBackend for Inventory {}
mod_api::impl_host_areas!(Inventory, except(items, players));
mod_api::impl_server_host_areas!(Inventory, except(mod_state));
mod_api::impl_backend_areas!(Inventory, except(keys, levels, players));
mod_api::impl_backend_mut_areas!(Inventory, except(items, levels, players));

impl PlayersHost for Inventory {
    fn player(&self, uuid: u128) -> Option<PlayerRef> {
        self.game.player(uuid)
    }
}
impl KeysBackend for Inventory {
    fn item_key_id(&self, key: ItemKey) -> String {
        self.game.item_key_id(key)
    }
}
impl LevelsClientBackend for Inventory {}
impl LevelsBackend for Inventory {
    fn level_block_state(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockState> {
        assert_eq!(level, self.game.level.level());
        assert_eq!(pos, POS);
        self.placed
    }
}
impl LevelsBackendMut for Inventory {
    fn level_remove_block(&mut self, level: LevelRef, pos: [i32; 3], moved: bool) -> bool {
        assert_eq!(level, self.game.level.level());
        assert_eq!(pos, POS);
        assert!(!moved);
        !self.refuse_removal && self.placed.take().is_some()
    }
    fn level_spawn_item(
        &mut self,
        _: LevelRef,
        _: f64,
        _: f64,
        _: f64,
        _: ItemStack,
        _: u32,
    ) -> Result<Option<mod_api::EntityRef>, StackWriteError> {
        Ok(None)
    }
}

impl ItemsHost for Inventory {
    fn item_key(&self, id: &Identifier) -> Option<ItemKey> {
        self.game.item_key(id)
    }
    fn max_stack_size(&self, item: ItemKey) -> Option<u32> {
        self.game.max_stack_size(item)
    }
}
impl ModStateServerHost for Inventory {
    fn transaction_open(&mut self) -> TransactionSeal {
        self.game.transaction_open()
    }
    fn transaction_close(&mut self, seal: &TransactionSeal, commit: bool) {
        self.game.transaction_close(seal, commit)
    }
    fn transaction_current(&self) -> Option<Transaction> {
        self.game.transaction_current()
    }
    fn transaction_depth(&self, tx: &Transaction) -> Option<u32> {
        self.game.transaction_depth(tx)
    }
}
impl PlayersBackend for Inventory {
    fn player_level(&self, player: PlayerRef) -> Option<LevelRef> {
        self.game.player_level(player)
    }
    fn player_dimension(&self, player: PlayerRef) -> Option<Identifier> {
        self.game.player_dimension(player)
    }
    fn player_is_creative(&self, player: PlayerRef) -> Option<bool> {
        self.game.player_is_creative(player)
    }
    fn player_persistent_data(&self, player: PlayerRef) -> Option<Compound> {
        self.reads.set(self.reads.get() + 1);
        self.game.player_persistent_data(player)
    }
    fn player_inventory_slots(&self, player: PlayerRef) -> Option<Vec<(u32, ItemStack)>> {
        Some(
            self.game
                .players
                .get(player.uuid())?
                .slots
                .iter()
                .filter(|(slot, _)| Some(**slot) != self.hidden)
                .map(|(&slot, item)| (slot as u32, item.clone()))
                .collect(),
        )
    }
}
impl PlayersBackendMut for Inventory {
    fn player_tell(
        &mut self,
        _: PlayerRef,
        _: mod_api::Text,
    ) -> Result<bool, mod_api::TextFormError> {
        Ok(true)
    }
    fn player_set_persistent_data(
        &mut self,
        player: PlayerRef,
        data: Compound,
    ) -> Result<(), PlayerDataRefusal> {
        if self.refuse_data {
            return Err(PlayerDataRefusal::Stale);
        }
        self.game.player_set_persistent_data(player, data)
    }
    fn player_set_inventory_slot(
        &mut self,
        player: PlayerRef,
        slot: u32,
        stack: Option<ItemStack>,
    ) -> Result<(), PlayerDataRefusal> {
        self.game
            .players
            .get_mut(player.uuid())
            .unwrap()
            .slots
            .insert(slot as i32, stack.unwrap());
        Ok(())
    }
    fn player_drop_item_naturally(
        &mut self,
        _: PlayerRef,
        stack: ItemStack,
    ) -> Result<bool, StackWriteError> {
        if self.refuse_drop {
            return Ok(false);
        }
        self.drops.push(stack);
        Ok(true)
    }
}
impl ItemsBackendMut for Inventory {
    fn game_stack(&mut self, place: &ItemPlace) -> Option<ItemStack> {
        if matches!(place, ItemPlace::PlayerSlot {slot, ..} if Some(*slot) == self.hidden) {
            return None;
        }
        self.game.game_stack(place)
    }
    fn game_insert(
        &mut self,
        place: &ItemPlace,
        resource: &ItemResource,
        amount: u32,
        tx: &Transaction,
    ) -> Result<u32, StackWriteError> {
        if matches!(place, ItemPlace::PlayerSlot {slot, ..} if Some(*slot) == self.refuse_slot) {
            return Ok(0);
        }
        self.game.game_insert(place, resource, amount, tx)
    }
}

fn fixture() -> (Inventory, PlayerRef, ItemStack, ItemStack) {
    let mut game = FakeHost::new();
    let glass = Identifier::parse("minecraft:glass").unwrap();
    game.registries.resolve_items([glass.clone()]).unwrap();
    let plain = ItemStack::new(game.item_key(&glass).unwrap(), 1).unwrap();
    let mut core = plain.clone();
    core.set_components(Compound::from([(
        "minecraft:custom_data".into(),
        Tag::compound([("purtmarsarea:core", Tag::String("0".into()))]),
    )]))
    .unwrap();
    game.join(1, 11);
    let player = game.player(1).unwrap();
    (
        Inventory {
            game,
            hidden: Some(0),
            refuse_slot: None,
            drops: Vec::new(),
            refuse_drop: false,
            refuse_data: false,
            refuse_removal: false,
            placed: Some(placement_state(0)),
            reads: Default::default(),
        },
        player,
        plain,
        core,
    )
}

const POS: [i32; 3] = [0, 64, 0];
const REFUND: &str = "purtmarsarea:pending_core_refund";

fn placement_state(index: u32) -> BlockState {
    let key = mod_api::__private::parts_installation::block_key(index);
    mod_api::BlockStateRecord::new(key, 0).into()
}

fn fail_save(plugin: &crate::Mod, host: &mut Inventory, player: PlayerRef, stack: &ItemStack) {
    let tmp = tempfile::tempdir().unwrap();
    let mut service = plugin.service();
    service.start(tmp.path().into());
    service.save().unwrap();
    // Refuse the backup write without compromising the original save.
    std::fs::create_dir(tmp.path().join("areas.yml.bak")).unwrap();
    service
        .pending_placements
        .insert(super::OWNER, super::area(10, POS, 3));
    drop(service);
    let mut event = mod_api::BlockItemPlacedEvent {
        stack,
        placer: Some(player),
        pos: POS,
        state: placement_state(0),
        dimension: "minecraft:overworld",
        face: mod_api::BlockFace::Up,
        click: [0.5; 3],
    };
    for _ in 0..2 {
        mod_api::Hooks::block_item_placed(plugin, host, &mut event);
    }
    assert!(plugin.service().index.areas.is_empty());
    assert!(plugin.service().pending_placements.is_empty());
}

fn pending(host: &Inventory) -> Option<&Tag> {
    host.game
        .players
        .get(1)?
        .persistent_data
        .get(&"PlayerPersisted".into())?
        .get(REFUND)
}

#[test]
fn failed_placement_with_denied_drops_reserves_one_original_core_before_consumption() {
    let (mut host, player, _, mut core) = fixture();
    let plugin = crate::Mod::default();
    let mut components = core.components().unwrap().as_nbt().clone();
    components.insert("minecraft:enchantment_glint_override".into(), Tag::Byte(1));
    core.set_components(components).unwrap();
    let single = core.clone();
    core.set_count(12).unwrap();
    host.refuse_drop = true;
    host.game
        .players
        .get_mut(1)
        .unwrap()
        .slots
        .insert(7, core.clone());
    fail_save(&plugin, &mut host, player, &core);
    assert!(host.placed.is_none());
    assert_eq!(host.game.players.get(1).unwrap().slots[&7], core);
    assert_eq!(
        pending(&host),
        Some(&Tag::Compound(single.to_nbt(&host).unwrap()))
    );
}

#[test]
fn a_refused_insert_rolls_back_earlier_slots_instead_of_dropping_the_balance() {
    let (mut host, player, _, mut core) = fixture();
    host.hidden = None;
    host.game.registries.item_component(
        "minecraft:glass",
        "minecraft:max_stack_size",
        Tag::Int(16),
    );
    host.refuse_slot = Some(1);
    core.set_count(33).unwrap();
    assert!(give_naturally(&mut host, player, core.clone()).is_err());
    assert!(host.game.players.get(1).unwrap().slots.is_empty());
    assert!(host.game.players.get(1).unwrap().given.is_empty() && host.drops.is_empty());
    host.refuse_slot = None;
    give_naturally(&mut host, player, core.clone()).unwrap();
    let after = host.game.players.get(1).unwrap();
    assert_eq!(after.slots.len(), 3);
    for (slot, count) in [(0, 16), (1, 16), (2, 1)] {
        core.set_count(count).unwrap();
        assert_eq!(after.slots[&slot], core);
    }
    assert!(after.given.is_empty() && host.drops.is_empty());
}

#[test]
fn hidden_stack_is_preserved_and_a_later_stack_is_filled_before_empty_slots() {
    let (mut host, player, plain, mut core) = fixture();
    let slots = &mut host.game.players.get_mut(1).unwrap().slots;
    slots.insert(0, plain.clone());
    slots.insert(2, plain.clone());
    core.set_count(62).unwrap();
    slots.insert(7, core.clone());
    core.set_count(5).unwrap();
    give_naturally(&mut host, player, core.clone()).unwrap();
    let after = host.game.players.get(1).unwrap();
    assert_eq!(after.slots.len(), 4);
    assert_eq!(after.slots[&0], plain);
    assert_eq!(after.slots[&2], plain);
    core.set_count(64).unwrap();
    assert_eq!(after.slots[&7], core);
    core.set_count(3).unwrap();
    assert_eq!(after.slots[&1], core);
    assert!(after.given.is_empty() && host.drops.is_empty());
}

#[test]
fn full_storage_drops_only_the_remainder_and_a_refused_drop_undoes_the_merge() {
    let (mut host, player, plain, mut core) = fixture();
    let slots = &mut host.game.players.get_mut(1).unwrap().slots;
    slots.extend((0..36).map(|slot| (slot, plain.clone())));
    core.set_count(63).unwrap();
    slots.insert(35, core.clone());
    let original = slots.clone();
    core.set_count(4).unwrap();
    host.refuse_drop = true;
    assert!(give_naturally(&mut host, player, core.clone()).is_err());
    assert_eq!(host.game.players.get(1).unwrap().slots, original);
    assert!(host.drops.is_empty() && host.game.players.get(1).unwrap().given.is_empty());
    host.refuse_drop = false;
    give_naturally(&mut host, player, core.clone()).unwrap();
    let after = host.game.players.get(1).unwrap();
    assert_eq!(after.slots[&0], plain);
    assert_eq!(after.slots[&35].count(), 64);
    assert!(after.given.is_empty());
    core.set_count(3).unwrap();
    assert_eq!(host.drops, [core]);
}

#[test]
fn a_full_inventory_and_a_failed_persistent_write_retry_after_login_without_dropping() {
    let (mut host, player, plain, core) = fixture();
    let plugin = crate::Mod::default();
    let original = Compound::from([
        ("keep".into(), Tag::Long(9)),
        (
            "PlayerPersisted".into(),
            Tag::compound([("slimefun:lumps", Tag::Byte(1))]),
        ),
    ]);
    let record = host.game.players.get_mut(1).unwrap();
    record.persistent_data = original.clone();
    record.slots.extend((0..36).map(|i| (i, plain.clone())));
    record.slots.insert(-106, core.clone());
    plugin
        .refunds
        .before_place(&mut host, player, &core)
        .unwrap();
    assert_eq!(host.game.players.get(1).unwrap().persistent_data, original);
    fail_save(&plugin, &mut host, player, &core);
    assert!(host.placed.is_none());
    // Horizon consumes the captured offhand slot after the notification.
    host.game.players.get_mut(1).unwrap().slots.remove(&-106);
    plugin.refunds.tick(&mut host);
    assert!(host.drops.is_empty());
    assert!(pending(&host).is_some());
    assert!(
        plugin
            .refunds
            .before_place(&mut host, player, &core)
            .is_err()
    );
    let reads = host.reads.get();
    for _ in 0..10 {
        plugin.refunds.tick(&mut host);
    }
    assert_eq!(host.reads.get(), reads);
    plugin.refunds.quit(1);
    host.game.players.get_mut(1).unwrap().slots.remove(&8);
    for _ in 0..25 {
        plugin.refunds.tick(&mut host);
    }
    assert_eq!(host.reads.get(), reads);
    let restarted = crate::Mod::default();
    restarted.refunds.join(1);
    host.refuse_data = true;
    restarted.refunds.tick(&mut host);
    assert!(pending(&host).is_some());
    assert!(!host.game.players.get(1).unwrap().slots.contains_key(&8));
    host.refuse_data = false;
    for _ in 0..25 {
        restarted.refunds.tick(&mut host);
    }
    assert_eq!(host.game.players.get(1).unwrap().persistent_data, original);
    assert_eq!(host.game.players.get(1).unwrap().slots[&8], core);
    restarted.refunds.join(1);
    restarted.refunds.tick(&mut host);
    let reads = host.reads.get();
    for _ in 0..45 {
        restarted.refunds.tick(&mut host);
    }
    assert_eq!(host.reads.get(), reads);
    let record = host.game.players.get(1).unwrap();
    assert_eq!(record.slots[&8], core);
    assert_eq!(record.slots[&0], plain);
    assert!(record.given.is_empty() && host.drops.is_empty());
}

#[test]
fn a_refused_inventory_insert_cannot_clear_a_reserved_core() {
    let (mut host, player, _, core) = fixture();
    host.hidden = None;
    let plugin = crate::Mod::default();
    fail_save(&plugin, &mut host, player, &core);
    host.refuse_slot = Some(0);
    plugin.refunds.tick(&mut host);
    assert!(pending(&host).is_some());
    assert!(host.game.players.get(1).unwrap().slots.is_empty());
    host.refuse_slot = None;
    for _ in 0..25 {
        plugin.refunds.tick(&mut host);
    }
    assert!(pending(&host).is_none());
    assert_eq!(host.game.players.get(1).unwrap().slots[&0], core);
    assert!(host.drops.is_empty());
}

#[test]
fn only_an_undone_survival_placement_can_create_a_refund() {
    for scenario in ["creative", "remove fails", "different block", "write fails"] {
        let (mut host, player, _, core) = fixture();
        host.game.players.get_mut(1).unwrap().creative = scenario == "creative";
        host.refuse_removal = scenario == "remove fails";
        if scenario == "different block" {
            host.placed = Some(placement_state(1));
        }
        host.refuse_data = scenario == "write fails";
        let plugin = crate::Mod::default();
        assert_eq!(
            plugin
                .refunds
                .before_place(&mut host, player, &core)
                .is_err(),
            host.refuse_data,
        );
        fail_save(&plugin, &mut host, player, &core);
        assert_eq!(host.placed.is_none(), scenario == "creative", "{scenario}");
        plugin.refunds.tick(&mut host);
        assert!(pending(&host).is_none(), "{scenario}");
        assert!(host.game.players.get(1).unwrap().slots.is_empty());
        assert!(host.drops.is_empty());
    }
}

#[test]
fn a_corrupt_pending_record_is_neither_spent_nor_overwritten() {
    let (mut host, player, plain, mut core) = fixture();
    let plugin = crate::Mod::default();
    core.set_count(2).unwrap();
    for entry in [
        Tag::Int(7),
        Tag::Compound(core.to_nbt(&host).unwrap()),
        Tag::Compound(plain.to_nbt(&host).unwrap()),
    ] {
        host.game.players.get_mut(1).unwrap().persistent_data = Compound::from([(
            "PlayerPersisted".into(),
            Tag::compound([(REFUND, entry.clone())]),
        )]);
        plugin.refunds.join(1);
        plugin.refunds.tick(&mut host);
        assert!(
            plugin
                .refunds
                .before_place(&mut host, player, &core)
                .is_err()
        );
        assert_eq!(pending(&host), Some(&entry));
        assert!(host.game.players.get(1).unwrap().slots.is_empty());
        assert!(host.drops.is_empty());
    }
}
