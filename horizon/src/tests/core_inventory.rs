use crate::cores::give_naturally;
use mod_api::{
    Backend, BackendMut, BackendMutRef, BackendRef, Compound, Host, Identifier, ItemKey, ItemPlace,
    ItemResource, ItemStack, PlayerDataRefusal, PlayerRef, ServerHost, StackWriteError, Tag,
    Transaction, TransactionSeal, prelude::*, testing::FakeHost,
};

// Model the real host's two views of a mod item that is no longer registered.
// Player reads omit it, but insertion must still work around the occupied slot.
struct Inventory {
    game: FakeHost,
    hidden: Option<i32>,
    refuse_slot: Option<i32>,
    drops: Vec<ItemStack>,
    refuse_drop: bool,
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
mod_api::impl_host_areas!(Inventory, except(items));
mod_api::impl_server_host_areas!(Inventory, except(mod_state));
mod_api::impl_backend_areas!(Inventory, except(players));
mod_api::impl_backend_mut_areas!(Inventory, except(items, players));

impl ItemsHost for Inventory {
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
        },
        player,
        plain,
        core,
    )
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
