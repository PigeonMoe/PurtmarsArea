use super::{Marker, give, marker};
use crate::tell;
use mod_api::{
    BlockItemPlacedEvent, Compound, HostTransaction, ItemStack, PlayerRef, ServerHost, Tag,
};
use std::{collections::HashMap, sync::Mutex};

const PERSISTED: &str = "PlayerPersisted";
const PENDING: &str = "purtmarsarea:pending_core_refund";
const BUSY: &str = "有领地核心尚未返还，请先腾出背包空间";
const UNAVAILABLE: &str = "目前无法安全返还领地核心，请稍后再试";
const CHECK: &str = "未能安全撤销放置，请联系管理员检查核心方块和背包";

// The durable record and the inventory share the same player save. This map
// only schedules checks for online players. Never hold its lock across host calls.
#[derive(Default)]
pub(crate) struct Refunds(Mutex<HashMap<u128, u8>>);

impl Refunds {
    pub(crate) fn join(&self, uuid: u128) {
        self.0.lock().unwrap().insert(uuid, 0);
    }

    pub(crate) fn quit(&self, uuid: u128) {
        self.0.lock().unwrap().remove(&uuid);
    }

    pub(crate) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    pub(crate) fn before_place(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        stack: &ItemStack,
    ) -> Result<(), &'static str> {
        // Prove we can write the complete item while placement is still
        // cancellable. This probe always aborts, even when the write works.
        let mut result = Err(UNAVAILABLE);
        let _ = host.transaction(|host, _| {
            result = reserve(host, player, stack).map(|_| ());
            Err::<(), _>(())
        });
        if result == Err(BUSY) {
            self.0.lock().unwrap().entry(player.uuid()).or_insert(0);
        }
        result
    }

    pub(super) fn undo(
        &self,
        host: &mut dyn ServerHost,
        player: PlayerRef,
        event: &BlockItemPlacedEvent<'_>,
    ) -> &'static str {
        // A preceding placement listener may have replaced the block. World
        // writes act immediately, so removal must be the last fallible step.
        let result = host.transaction(|host, _| {
            let level = player.level(host).ok_or(CHECK)?;
            if player.dimension(host).ok_or(CHECK)?.to_string() != event.dimension
                || level.block_state(host, event.pos) != Some(event.state)
            {
                return Err(CHECK);
            }
            let owed = reserve(host, player, event.stack)?;
            if !level.remove_block(host, event.pos, false) {
                return Err(CHECK);
            }
            Ok(owed)
        });
        match result {
            Ok(true) => {
                self.join(player.uuid());
                "已撤销放置，核心将在背包有空间时返还"
            }
            Ok(false) => "已撤销放置",
            Err(_) => CHECK,
        }
    }

    pub(crate) fn tick(&self, host: &mut dyn ServerHost) {
        let mut due = Vec::new();
        self.0.lock().unwrap().retain(|&uuid, wait| {
            if *wait > 0 {
                *wait -= 1;
                true
            } else {
                due.push(uuid);
                false
            }
        });
        for uuid in due {
            let Some(player) = host.player(uuid) else {
                continue;
            };
            match deliver(host, player) {
                Ok(true) => tell(host, player, "领地核心已返还到背包"),
                Ok(false) => {}
                Err(()) => {
                    self.0.lock().unwrap().entry(uuid).or_insert(19);
                }
            }
        }
    }
}

// BlockItemPlaced runs before the game consumes the original slot. Never
// overwrite it or copy the identity of a stack the player may still hold.
fn reserve(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    stack: &ItemStack,
) -> Result<bool, &'static str> {
    let mut data = player.persistent_data(host).ok_or(UNAVAILABLE)?;
    let Tag::Compound(saved) = data
        .entry(PERSISTED.into())
        .or_insert_with(|| Tag::Compound(Compound::new()))
    else {
        return Err(UNAVAILABLE);
    };
    if saved.contains_key(&PENDING.into()) {
        return Err(BUSY);
    }
    if player.is_creative(host).ok_or(UNAVAILABLE)? {
        return Ok(false);
    }
    let mut one = stack.clone();
    one.set_count(1).map_err(|_| UNAVAILABLE)?;
    let item = one.to_nbt(host).ok_or(UNAVAILABLE)?;
    saved.insert(PENDING.into(), Tag::Compound(item));
    player
        .set_persistent_data(host, data)
        .map_err(|_| UNAVAILABLE)?;
    Ok(true)
}

fn deliver(host: &mut dyn ServerHost, player: PlayerRef) -> Result<bool, ()> {
    let mut data = player.persistent_data(host).ok_or(())?;
    let Some(Tag::Compound(saved)) = data.get_mut(&PERSISTED.into()) else {
        return Ok(false);
    };
    let Some(record) = saved.remove(&PENDING.into()) else {
        return Ok(false);
    };
    let Tag::Compound(item) = record else {
        return Err(());
    };
    let stack = ItemStack::from_nbt(host, &item).ok_or(())?;
    if stack.count() != 1
        || !matches!(marker(&stack), Some(Marker::Core(_)))
        || stack.to_nbt(host).as_ref() != Some(&item)
    {
        return Err(());
    }
    // Inventory and player data are both journaled. A full or unavailable
    // inventory keeps the receipt. An item entity could be rejected or stolen.
    host.transaction(|host, _| {
        player.set_persistent_data(host, data).map_err(|_| ())?;
        give(host, player, stack, false).map_err(|_| ())?;
        Ok(true)
    })
}
