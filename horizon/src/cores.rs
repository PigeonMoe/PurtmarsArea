use crate::{
    Mod, message, presentation,
    store::{Config, Item},
    tell,
};
use mod_api::{
    BlockItemPlacedEvent, Compound, HostBlockStates, HostTransaction, Identifier, ItemKey,
    ItemPlace, ItemResource, ItemStack, PlayerRef, ServerHost, Tag,
};
use uuid::Uuid;

mod refunds;
pub(super) use refunds::Refunds;

const CORE: &str = "purtmarsarea:core";
const BROKEN: &str = "purtmarsarea:broken-core";
const LIFE_SKILLS_ITEM: &str = "pigeonmoe:life_skills_item";
const UPGRADE_KIT: &str = "territory_upgrade_kit";
const EXPANSION_RULER: &str = "claim_ruler";

pub enum Marker {
    Core(String),
    Broken,
}

pub(super) fn give_naturally(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    stack: ItemStack,
) -> Result<(), String> {
    give(host, player, stack, true)
}

fn give(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    stack: ItemStack,
    drop_overflow: bool,
) -> Result<(), String> {
    enum SlotError {
        Hidden,
        Refused,
    }
    let resource = ItemResource::of(&stack);
    let mut slots: [Option<ItemStack>; 36] = std::array::from_fn(|_| None);
    for (slot, existing) in player.inventory_slots(host).ok_or("无法读取玩家背包")? {
        if let Some(slot) = slots.get_mut(slot as usize) {
            *slot = Some(existing);
        }
    }
    let limit = host
        .max_stack_size(stack.item())
        .filter(|limit| *limit > 0)
        .ok_or("无法读取核心堆叠上限")?;
    let storage = slots.iter().enumerate();
    let compatible = storage.clone().filter(|(_, slot)| {
        slot.as_ref()
            .is_some_and(|existing| existing.is_stackable_with(&stack))
    });
    let empty = storage.filter(|(_, slot)| slot.is_none());
    let mut count = stack.count();
    host.transaction(|host, _| {
        for (slot, existing) in compatible.chain(empty) {
            if count == 0 {
                return Ok(());
            }
            let stored = existing.as_ref().map_or(0, ItemStack::count);
            let inserted = limit.saturating_sub(stored).min(count);
            if inserted == 0 {
                continue;
            }
            let place = ItemPlace::PlayerSlot {
                player: player.uuid(),
                slot: slot as i32,
            };
            // A removed mod's stack is omitted from inventory_slots. PlayerSlot
            // can redirect an insert elsewhere (even to a drop) and still report
            // success. Roll back that spill before trying the next candidate.
            let result = host.transaction(|host, tx| {
                if place.insert(host, tx, &resource, inserted) != inserted {
                    return Err(SlotError::Refused);
                }
                match place.stack(host) {
                    Some(after)
                        if after.count() == stored + inserted && resource.matches(&after) =>
                    {
                        Ok(())
                    }
                    None if existing.is_none() => Err(SlotError::Hidden),
                    _ => Err(SlotError::Refused),
                }
            });
            match result {
                Ok(()) => count -= inserted,
                Err(SlotError::Hidden) => continue,
                Err(SlotError::Refused) => return Err("核心发放失败，请检查玩家背包".into()),
            }
        }
        if count > 0 {
            if !drop_overflow {
                return Err("请为返还的领地核心留出背包空间".into());
            }
            // Paper dropItemNaturally receives the original remainder even above the material limit.
            let mut overflow = stack.clone();
            overflow.set_count(count).map_err(|_| "无效核心物品数量")?;
            if !player
                .drop_item_naturally(host, overflow)
                .map_err(|error| format!("核心掉落失败：{error:?}"))?
            {
                return Err("核心掉落失败".into());
            }
        }
        Ok(())
    })
}

pub fn is_upgrade_kit(item: &ItemStack) -> bool {
    has_life_skills_marker(item, UPGRADE_KIT)
}

pub fn is_expansion_ruler(host: &dyn ServerHost, item: &ItemStack) -> bool {
    has_life_skills_marker(item, EXPANSION_RULER) && item.item().id(host) == "minecraft:compass"
}

fn has_life_skills_marker(item: &ItemStack, expected: &str) -> bool {
    matches!(
        item.components()
            .and_then(|patch| patch.as_nbt().get(&"minecraft:custom_data".into()))
            .and_then(|data| data.get(LIFE_SKILLS_ITEM)),
        Some(Tag::String(id)) if id.0.iter().copied().eq(expected.encode_utf16())
    )
}

pub fn marker(item: &ItemStack) -> Option<Marker> {
    let Tag::Compound(data) = item
        .components()?
        .as_nbt()
        .get(&"minecraft:custom_data".into())?
    else {
        return None;
    };
    let tags = [
        Some(data),
        match data.get(&"PublicBukkitValues".into()) {
            Some(Tag::Compound(data)) => Some(data),
            _ => None,
        },
    ];
    if tags
        .iter()
        .flatten()
        .any(|data| matches!(data.get(&BROKEN.into()), Some(Tag::String(_))))
    {
        return Some(Marker::Broken);
    }
    tags.iter()
        .flatten()
        .find_map(|data| match data.get(&CORE.into()) {
            Some(Tag::String(id)) => Some(Marker::Core(id.to_string_lossy())),
            _ => None,
        })
}

pub fn item_id(item: &Item) -> String {
    // Material.matchMaterial strips the vanilla prefix, collapses whitespace to
    // underscores, and ignores punctuation before looking up the enum name.
    // Keep explicit Horizon registry IDs for modded materials.
    if let Some((namespace, _)) = item.material.split_once(':')
        && !namespace.eq_ignore_ascii_case("minecraft")
    {
        return item.material.to_ascii_lowercase();
    }
    let material = item
        .material
        .split_once(':')
        .map_or(item.material.as_str(), |(_, path)| path);
    let mut id = String::from("minecraft:");
    let mut whitespace = false;
    for ch in material.to_uppercase().chars() {
        if ch.is_ascii_whitespace() {
            if !whitespace {
                id.push('_');
            }
        } else if ch.is_ascii_alphanumeric() || ch == '_' {
            id.push(ch.to_ascii_lowercase());
        }
        whitespace = ch.is_ascii_whitespace();
    }
    id
}

fn material_key(host: &dyn ServerHost, item: &Item, broken: bool) -> Result<ItemKey, String> {
    let id = item_id(item);
    let item_key = Identifier::parse(&id)
        .ok()
        .filter(|id| {
            id.namespace() != "minecraft" || !matches!(id.path(), "air" | "cave_air" | "void_air")
        })
        .and_then(|id| host.item_key(&id))
        .ok_or("请使用 26.2 材质名称，不能使用旧数字 ID")?;
    if !broken
        && !host.block_state_id(&id).is_some_and(|state| {
            let states = host.block_states();
            states.blocks_motion(state) == Some(true) && states.is_fallable(state) == Some(false)
        })
    {
        return Err("核心必须是不受重力影响的方块".into());
    }
    Ok(item_key)
}

pub fn validate(host: &dyn ServerHost, config: &Config) -> Result<(), String> {
    for (id, core) in &config.cores {
        material_key(host, &core.item, false).map_err(|error| format!("核心 {id}：{error}"))?;
        material_key(host, &core.drop_item(), true)
            .map_err(|error| format!("核心 {id} 的掉落物：{error}"))?;
    }
    Ok(())
}

pub fn build(
    host: &dyn ServerHost,
    item: &Item,
    id: &str,
    count: u32,
    broken: bool,
) -> Result<ItemStack, String> {
    let item_key = material_key(host, item, broken)?;
    let mut stack = ItemStack::new(item_key, count).ok_or("无效核心物品数量")?;
    let marker = if broken { BROKEN } else { CORE };
    let data = Compound::from([(
        "PublicBukkitValues".into(),
        Tag::Compound(Compound::from([(marker.into(), Tag::String(id.into()))])),
    )]);
    let mut components = Compound::from([
        ("minecraft:custom_data".into(), Tag::Compound(data)),
        ("minecraft:custom_name".into(), text(&item.name)),
    ]);
    let mut lore: Vec<Tag> = item.lore.iter().map(|line| text(line)).collect();
    if broken
        && !item
            .lore
            .iter()
            .any(|line| plain_color(line).contains("修补后可继续使用"))
    {
        lore.push(text("&7修补后可继续使用"));
    }
    if !lore.is_empty() {
        components.insert("minecraft:lore".into(), Tag::List(lore));
    }
    if item.shiny {
        components.insert(
            "minecraft:enchantments".into(),
            Tag::compound([("minecraft:unbreaking", Tag::Int(1))]),
        );
        components.insert(
            "minecraft:tooltip_display".into(),
            Tag::compound([(
                "hidden_components",
                Tag::List(vec![Tag::String("minecraft:enchantments".into())]),
            )]),
        );
    }
    stack
        .set_components(components)
        .map_err(|e| format!("{e:?}"))?;
    Ok(stack)
}

pub fn plain_color(value: &str) -> String {
    let mut chars = value.chars().peekable();
    let mut plain = String::new();
    while let Some(char) = chars.next() {
        if matches!(char, '&' | '§')
            && chars
                .peek()
                .is_some_and(|next| "0123456789abcdefklmnor".contains(next.to_ascii_lowercase()))
        {
            chars.next();
        } else {
            plain.push(char);
        }
    }
    plain
}

const COLORS: &[&str] = &[
    "black",
    "dark_blue",
    "dark_green",
    "dark_aqua",
    "dark_red",
    "dark_purple",
    "gold",
    "gray",
    "dark_gray",
    "blue",
    "green",
    "aqua",
    "red",
    "light_purple",
    "yellow",
    "white",
];

pub fn text(value: &str) -> Tag {
    let mut children = Vec::new();
    let mut buffer = String::new();
    let mut style = TextFormat::default();
    let mut chars = value.chars().peekable();
    while let Some(char) = chars.next() {
        let Some(code) = chars
            .peek()
            .copied()
            .filter(|next| "0123456789abcdefklmnor".contains(next.to_ascii_lowercase()))
            .filter(|_| matches!(char, '&' | '§'))
        else {
            buffer.push(char);
            continue;
        };
        chars.next();
        if !buffer.is_empty() {
            children.push(style.component(&std::mem::take(&mut buffer)));
        }
        if let Some(color) = code.to_digit(16) {
            style = TextFormat {
                color: COLORS[color as usize],
                ..TextFormat::default()
            };
        } else if code.eq_ignore_ascii_case(&'r') {
            style = TextFormat::default();
        } else {
            style.decorations.insert(code.to_ascii_lowercase());
        }
    }
    if !buffer.is_empty() {
        children.push(style.component(&buffer));
    }
    // A blank line is a literal. Vanilla rejects an explicitly empty "extra".
    if children.is_empty() {
        return Tag::compound([("text", Tag::String("".into())), ("italic", Tag::Byte(0))]);
    }
    if children.len() == 1 {
        return children.pop().unwrap();
    }
    Tag::Compound(Compound::from([
        ("text".into(), Tag::String("".into())),
        ("italic".into(), Tag::Byte(0)),
        ("extra".into(), Tag::List(children)),
    ]))
}

#[test]
fn blank_core_lore_omits_the_optional_sibling_list() {
    for value in ["", "&a", "§b&l"] {
        let line = text(value);
        assert_eq!(line.get("text"), Some(&Tag::String("".into())));
        assert_eq!(line.get("italic"), Some(&Tag::Byte(0)));
        assert!(line.get("extra").is_none());
    }
    assert!(matches!(text("&aA&bB").get("extra"), Some(Tag::List(parts)) if parts.len() == 2));
}

struct TextFormat {
    color: &'static str,
    decorations: std::collections::BTreeSet<char>,
}

impl Default for TextFormat {
    fn default() -> Self {
        Self {
            color: "white",
            decorations: Default::default(),
        }
    }
}

impl TextFormat {
    fn component(&self, value: &str) -> Tag {
        let mut node = Compound::from([
            ("text".into(), Tag::String(value.into())),
            ("color".into(), Tag::String(self.color.into())),
            (
                "italic".into(),
                Tag::Byte(i8::from(self.decorations.contains(&'o'))),
            ),
        ]);
        for (code, key) in [
            ('k', "obfuscated"),
            ('l', "bold"),
            ('m', "strikethrough"),
            ('n', "underlined"),
        ] {
            if self.decorations.contains(&code) {
                node.insert(key.into(), Tag::Byte(1));
            }
        }
        Tag::Compound(node)
    }
}

pub fn placed(plugin: &Mod, host: &mut dyn ServerHost, event: &BlockItemPlacedEvent<'_>) {
    let Some(player) = event.placer else { return };
    let Some(Marker::Core(core_id)) = marker(event.stack) else {
        return;
    };
    let key = Uuid::from_u128(player.uuid());
    let result = {
        let mut service = plugin.service();
        let world = service.world(event.dimension).to_owned();
        let std::collections::hash_map::Entry::Occupied(entry) =
            service.pending_placements.entry(key)
        else {
            return;
        };
        let pending = entry.get();
        if pending.world != world
            || pending.volumes[0].core_pos != event.pos
            || pending.volumes[0].core != core_id
        {
            return;
        }
        let area = entry.remove();
        let id = area.id;
        service
            .change(|index, _| index.add(area))
            .map(|_| service.occupation(key, id))
    };
    match result {
        Ok(owner) => {
            tell(host, player, "领地已创建，右键核心进行管理");
            if let Some(owner) = owner {
                presentation::occupation(host, player, &owner);
            }
        }
        Err(error) => {
            let outcome = plugin.refunds.undo(host, player, event);
            let _ = player.tell(host, message(format!("无法保存领地：{error}。{outcome}")));
        }
    }
}

#[cfg(test)]
mod tests;
