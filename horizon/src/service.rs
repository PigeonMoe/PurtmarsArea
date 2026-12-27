use crate::{
    model::{Area, AreaIndex, ExpansionDirection, Flag, Member, Point, Volume, player_name},
    store::{Config, KnownPlayers, Settings, Store},
};
use mod_api::{Hand, ItemStack};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::atomic::{AtomicU32, Ordering},
};
use uuid::Uuid;

// A client can follow a server-only core click with Item.use for the same press.
const RULER_FALLTHROUGH_MILLIS: u64 = 150;

pub struct Actor {
    pub uuid: Uuid,
    pub name: String,
    pub operator: bool,
    // Read-only authority is present only on supported server hooks. An explicit denial stays denied.
    pub named: crate::permissions::Resolved,
}

#[derive(Clone, Copy)]
pub struct Expansion {
    pub area: Uuid,
    pub core: Point,
    pub direction: ExpansionDirection,
}

impl Actor {
    pub fn admin(&self, settings: &Settings) -> bool {
        self.named.admin.unwrap_or_else(|| {
            settings.permission(self.uuid, crate::permissions::ADMIN, self.operator)
        })
    }

    pub fn manages(&self, settings: &Settings, area: &Area) -> bool {
        self.admin(settings) || area.is_owner(self.uuid, &self.name)
    }
}

struct LockedBlockClick {
    dimension: String,
    pos: Point,
    hand: Hand,
    stack: ItemStack,
}

#[derive(Default)]
pub struct Service {
    pub store: Option<Store>,
    pub config: Option<Config>,
    pub index: AreaIndex,
    pub error: Option<String>,
    pub denials: BTreeMap<Flag, u64>,
    pub explosions: VecDeque<String>,
    pub known_players: KnownPlayers,
    known_player_storage_ok: bool,
    pub clicked_cores: HashMap<Uuid, (String, mod_api::ItemStack)>,
    ruler_block_clicks: HashMap<Uuid, (String, u64)>,
    locked_block_clicks: HashMap<Uuid, LockedBlockClick>,
    pub pending_placements: HashMap<Uuid, Area>,
    pub slimefun_loaded: bool,
    pub menus: HashMap<Uuid, crate::menu::Menu>,
    pub menu_clicks: Vec<crate::menu::PendingClick>,
    pub member_inputs: HashMap<Uuid, crate::menu::MemberInput>,
    pub ticks: u64,
    particle_seconds: u64,
    pub transit_entities: HashMap<u128, u64>,
    pub pending_notices: Vec<(Uuid, String)>,
    pub denied_shots: HashMap<crate::combat::Shot, Option<(Uuid, Flag)>>,
    pub clock_millis: u64,
    notices: HashMap<Uuid, u64>,
    occupations: HashMap<Uuid, (Uuid, u64)>,
}

impl Service {
    #[cfg(test)]
    pub fn start(&mut self, path: std::path::PathBuf) {
        self.start_validated(path, |_| Ok(()));
    }

    #[cfg(test)]
    pub fn start_validated(
        &mut self,
        path: std::path::PathBuf,
        validate: impl FnOnce(&Config) -> Result<(), String>,
    ) {
        self.start_store(Store::new(path), validate);
    }

    pub fn start_store(
        &mut self,
        store: Store,
        validate: impl FnOnce(&Config) -> Result<(), String>,
    ) {
        *self = Self {
            store: Some(store),
            ..Self::default()
        };
        if let Some(store) = &self.store {
            if let Err(error) = store.initialise_config() {
                self.error = Some(error);
                return;
            }
            match store.load_known() {
                Ok(players) => {
                    self.known_players = players;
                    self.known_player_storage_ok = true;
                }
                Err(error) => mod_api::log_info(&format!("[PurtmarsArea] 无法载入玩家记录：{error}")),
            }
        }
        if let Err(error) = self.seed_known() {
            mod_api::log_info(&format!("[PurtmarsArea] 无法导入已验证的玩家记录：{error}"));
        }
        if let Err(error) = self.reload(validate) {
            mod_api::log_info(&format!("[PurtmarsArea] 启动时进入保护锁定模式：{error}"));
        }
    }

    fn seed_known(&mut self) -> Result<(), String> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        let known = store.migrated_players()?;
        let mut seen: std::collections::HashSet<_> =
            self.known_players.values().map(|(id, _)| *id).collect();
        let mut added = false;
        for (key, identity) in known {
            if let std::collections::btree_map::Entry::Vacant(entry) = self.known_players.entry(key)
                && seen.insert(identity.0)
            {
                entry.insert(identity);
                added = true;
            }
        }
        if added && self.known_player_storage_ok {
            store.save_known(&self.known_players)?;
        }
        Ok(())
    }

    // A name lookup is not a login. Never re-key legacy claims or update the
    // player's saved name while resolving a menu icon or an /area add request.
    pub fn resolve_member(
        &self,
        host: &dyn mod_api::ServerHost,
        name: &str,
    ) -> Option<(Uuid, String)> {
        if !player_name(name) {
            return None;
        }
        if let Some(player) = host.players().player_by_name(name) {
            let current = player.name(host)?;
            return current
                .eq_ignore_ascii_case(name)
                .then(|| (Uuid::from_u128(player.uuid()), current));
        }
        if let Some((uuid, known)) = self.known_players.get(&name.to_ascii_lowercase()) {
            return (known.eq_ignore_ascii_case(name) && host.player(uuid.as_u128()).is_none())
                .then(|| (*uuid, known.clone()));
        }
        let profile = host.profile_by_name(name)?;
        let uuid = Uuid::from_u128(profile.uuid);
        // The host cache can outlive a rename. Don't resurrect a former
        // name for a UUID already known by another name.
        if !profile.name.eq_ignore_ascii_case(name)
            || host.player(profile.uuid).is_some()
            || self.known_players.values().any(|(known, _)| *known == uuid)
            || host.player_last_played(profile.uuid).is_none()
        {
            return None;
        }
        Some((uuid, profile.name))
    }

    fn invalidate_editors(&mut self) {
        self.member_inputs.clear();
        self.menus.clear();
        self.menu_clicks.clear();
    }

    pub fn reload(
        &mut self,
        validate: impl FnOnce(&Config) -> Result<(), String>,
    ) -> Result<(), String> {
        self.invalidate_editors();
        self.locked_block_clicks.clear();
        self.occupations.clear();
        let store = self.store.as_ref().ok_or("领地插件尚未加载")?;
        match store.config().and_then(|mut config| {
            validate(&config)?;
            let index = store.load_worlds(&mut config.settings)?;
            Ok((config, index))
        }) {
            Ok((config, index)) => {
                self.index = index;
                self.config = Some(config);
                self.error = None;
                Ok(())
            }
            Err(error) => {
                self.error = Some(error.clone());
                Err(error)
            }
        }
    }

    pub fn ready(&self) -> Result<&Config, String> {
        if self.error.is_some() {
            return Err("领地系统已锁定，请联系管理员修复配置或数据".into());
        }
        self.config
            .as_ref()
            .ok_or_else(|| "领地插件尚未加载".into())
    }

    pub fn boundary_draw_due(&mut self) -> bool {
        if self.ticks == 0 || !self.ticks.is_multiple_of(20) {
            return false;
        }
        let Ok(config) = self.ready() else {
            return false;
        };
        // Paper's repeating task runs every 20 ticks and only counts healthy runs.
        let period = config.settings.particle.effective().period as u64;
        self.particle_seconds = self.particle_seconds.saturating_add(1);
        self.particle_seconds.is_multiple_of(period)
    }

    pub fn world<'a>(&'a self, dimension: &'a str) -> &'a str {
        self.config
            .as_ref()
            .map_or(dimension, |c| c.settings.world(dimension))
    }

    pub fn at(&self, dimension: &str, pos: Point) -> Option<&Area> {
        self.index.at(self.world(dimension), pos)
    }

    pub fn core(&self, dimension: &str, pos: Point) -> Option<&Area> {
        self.at(dimension, pos)
            .filter(|area| area.core(pos).is_some())
    }

    pub fn record_ruler_block_click(&mut self, player: Uuid, dimension: &str, now: u64) {
        self.ruler_block_clicks.insert(player, (dimension.into(), now));
    }

    pub fn take_ruler_fallthrough(&mut self, player: Uuid, dimension: &str, now: u64) -> bool {
        self.ruler_block_clicks.remove(&player).is_some_and(|(world, at)| {
            world == dimension && now.saturating_sub(at) <= RULER_FALLTHROUGH_MILLIS
        })
    }

    pub fn deny_locked_block_click(
        &mut self,
        player: Uuid,
        dimension: &str,
        pos: Point,
        hand: Hand,
        stack: Option<&ItemStack>,
    ) -> bool {
        if self.error.is_none() {
            return false;
        }
        if let Some(stack) = stack {
            self.locked_block_clicks.insert(
                player,
                LockedBlockClick {
                    dimension: dimension.into(),
                    pos,
                    hand,
                    stack: stack.clone(),
                },
            );
        } else {
            self.locked_block_clicks.remove(&player);
        }
        self.queue_denial(player, Flag::Build);
        true
    }

    pub fn deny_locked_item_click(
        &mut self,
        player: Uuid,
        dimension: &str,
        hand: Hand,
        stack: &ItemStack,
        aimed_block: impl FnOnce() -> Option<Point>,
    ) -> bool {
        if self.error.is_none() {
            return false;
        }
        // Paper reuses a matching block event when the client follows it with
        // use-item. A fresh air click still gets its own event and denial.
        if self.locked_block_clicks.contains_key(&player)
            && let Some(pos) = aimed_block()
            && let Some(previous) = self.locked_block_clicks.remove(&player)
            && previous.dimension == dimension
            && previous.pos == pos
            && previous.hand == hand
            && previous.stack.is_stackable_with(stack)
        {
            return true;
        }
        self.queue_denial(player, Flag::Build);
        true
    }

    pub fn allowed(&self, actor: &Actor, dimension: &str, pos: Point, flag: Flag) -> bool {
        let Ok(config) = self.ready() else {
            return false;
        };
        if actor.named.bypass.unwrap_or_else(|| {
            config
                .settings
                .permission(actor.uuid, crate::permissions::BYPASS, actor.operator)
        }) {
            return true;
        }
        self.at(dimension, pos).map_or_else(
            || {
                !config
                    .settings
                    .claim_world
                    .get(self.world(dimension))
                    .is_some_and(|flags| flags.contains(&flag))
            },
            |area| {
                area.allows(
                    flag,
                    actor.uuid,
                    &actor.name,
                    config.settings.default_for(flag),
                )
            },
        )
    }

    pub fn allows_device_build(
        &self,
        uuid: Uuid,
        online_name: Option<&str>,
        operator: bool,
        dimension: &str,
        pos: Point,
        bypass: Option<bool>,
    ) -> bool {
        if self.store.is_none() {
            return true;
        }
        let actor = self.device_actor(uuid, online_name, operator, bypass);
        self.core(dimension, pos).is_none() && self.allowed(&actor, dimension, pos, Flag::Build)
    }

    pub fn device_actor(
        &self,
        uuid: Uuid,
        online_name: Option<&str>,
        operator: bool,
        bypass: Option<bool>,
    ) -> Actor {
        let name = online_name.or_else(|| {
            self.known_players
                .values()
                .find(|(known, _)| *known == uuid)
                .map(|(_, name)| name.as_str())
        });
        Actor {
            uuid,
            name: name.unwrap_or_default().to_owned(),
            operator,
            named: crate::permissions::Resolved {
                bypass,
                ..Default::default()
            },
        }
    }

    pub fn natural(&self, dimension: &str, pos: Point, flag: Flag) -> bool {
        let Ok(config) = self.ready() else {
            return false;
        };
        self.at(dimension, pos)
            .is_none_or(|area| area.enabled(flag, config.settings.default_for(flag)))
    }

    pub fn crosses(&self, dimension: &str, from: Point, to: Point) -> bool {
        self.at(dimension, from).map(|area| area.id) != self.at(dimension, to).map(|area| area.id)
    }

    pub fn blocks_flow(&self, dimension: &str, from: Point, to: Point, flag: Flag) -> bool {
        self.store.is_some()
            && (self.core(dimension, to).is_some()
                || !self.natural(dimension, from, flag)
                || !self.natural(dimension, to, flag))
    }

    pub fn blocks_piston(
        &self,
        dimension: &str,
        origin: Point,
        direction: Point,
        mut affected: impl Iterator<Item = Point>,
    ) -> bool {
        if self.store.is_none() {
            return false;
        }
        let within = |pos| {
            !self.crosses(dimension, origin, pos)
                && self.natural(dimension, pos, Flag::RedstonePerform)
                && self.core(dimension, pos).is_none()
        };
        let step = |pos: Point| std::array::from_fn(|i| pos[i].saturating_add(direction[i]));
        !within(origin)
            || !within(step(origin))
            || affected.any(|pos| !within(pos) || !within(step(pos)))
    }

    pub fn blocks_physical_trigger(
        &mut self,
        dimension: &str,
        pos: Point,
        player: Option<&Actor>,
        flag: Flag,
    ) -> bool {
        if self.store.is_none() {
            return false;
        }
        if flag == Flag::Build && self.core(dimension, pos).is_some() {
            return true;
        }
        let Some(actor) = player else {
            return !self.natural(dimension, pos, Flag::Build);
        };
        let denied = !self.allowed(actor, dimension, pos, flag);
        if denied {
            self.queue_denial(actor.uuid, flag);
        }
        denied
    }

    pub fn blocks_egg_trample(&self, dimension: &str, pos: Point, is_player: bool) -> bool {
        self.store.is_some() && !is_player && !self.natural(dimension, pos, Flag::Build)
    }

    pub fn blocks_falling(
        &self,
        dimension: &str,
        target: Point,
        origin: Option<(&str, Point)>,
    ) -> bool {
        let claim = self.at(dimension, target);
        self.store.is_some()
            && (claim.is_some_and(|area| area.core(target).is_some())
                || (origin.is_none_or(|(origin_dimension, origin)| {
                    self.at(origin_dimension, origin).map(|area| area.id)
                        != claim.map(|area| area.id)
                }) && !self.natural(dimension, target, Flag::Falling)))
    }

    pub fn blocks_growth(
        &mut self,
        dimension: &str,
        origin: Point,
        target: Point,
        structure: bool,
        fertilized: bool,
        player: Option<&Actor>,
    ) -> bool {
        if self.store.is_none() {
            return false;
        }
        if self.core(dimension, target).is_some()
            || (structure
                && self.crosses(dimension, origin, target)
                && !self.natural(dimension, target, Flag::Build))
        {
            return true;
        }
        if !fertilized {
            return false;
        }
        match player {
            Some(actor) => {
                let denied = !self.allowed(actor, dimension, target, Flag::Build);
                if denied {
                    self.queue_denial(actor.uuid, Flag::Build);
                }
                denied
            }
            None => !self.natural(dimension, target, Flag::Build),
        }
    }

    pub fn denial(&mut self, actor: Uuid, flag: Flag) -> Option<String> {
        let count = self.denials.entry(flag).or_default();
        *count = count.saturating_add(1);
        let now = self.clock_millis;
        if self
            .notices
            .get(&actor)
            .is_some_and(|last| now.saturating_sub(*last) <= 1000)
        {
            return None;
        }
        self.notices.insert(actor, now);
        Some(if self.error.is_some() {
            "领地系统已锁定，请联系管理员".into()
        } else {
            format!("此处不允许：{}", flag.title())
        })
    }

    pub fn queue_denial(&mut self, player: Uuid, flag: Flag) {
        if let Some(notice) = self.denial(player, flag) {
            self.pending_notices.push((player, notice));
        }
    }

    pub fn occupation(&mut self, player: Uuid, area: Uuid) -> Option<String> {
        let now = self.clock_millis;
        if self
            .occupations
            .get(&player)
            .is_some_and(|(id, last)| *id == area && now.saturating_sub(*last) < 2000)
        {
            return None;
        }
        let owner = self.index.areas.get(&area)?.owner_name.clone();
        self.occupations.insert(player, (area, now));
        Some(owner)
    }

    pub fn explosion(&mut self, event: &mut mod_api::ExplosionBlocksEvent<'_>) -> bool {
        if self.store.is_none() {
            return false;
        }
        let dimension = event.dimension;
        let (hits, first) = event.blocks.iter().fold((0, None), |(hits, first), &p| {
            if self.core(dimension, p).is_some() || !self.natural(dimension, p, Flag::Explosion) {
                (hits + 1, first.or(Some(p)))
            } else {
                (hits, first)
            }
        });
        let world = self.world(dimension);
        let coordinates = |[x, y, z]: Point| format!("{world} {x},{y},{z}");
        let time = explosion_local_time(event.local_second);
        let source = explosion_source_label(event.source_id, event.entity_source);
        let mut line = format!(
            "{time} | {source} | {} | 候选方块 {} | 受保护 {hits}",
            coordinates(event.origin),
            event.blocks.len(),
        );
        if let Some(pos) = first {
            line.push_str(&format!(
                " | 已取消整批方块破坏 | 首个命中 {}",
                coordinates(pos)
            ));
            event.blocks.clear();
        } else {
            line.push_str(" | 未命中保护范围");
        }
        self.explosions.truncate(9);
        self.explosions.push_front(line);
        hits > 0
    }

    pub fn save(&mut self) -> Result<(), String> {
        self.ready()?;
        let store = self.store.as_ref().ok_or("领地插件尚未加载")?;
        if let Err(error) = store.save(&self.index) {
            self.recover_failed_save(&error);
            return Err(format!("修改未完成：{error}"));
        }
        Ok(())
    }

    fn recover_failed_save(&mut self, error: &str) {
        // Paper discards the old Area objects on recovery. A surviving UUID
        // alone cannot authorize actions queued against the previous data.
        self.invalidate_editors();
        let (Some(store), Some(config)) = (&self.store, &mut self.config) else {
            return;
        };
        match store.load_worlds(&mut config.settings) {
            Ok(restored) => self.index = restored,
            Err(restore) => {
                mod_api::log_info(&format!("[PurtmarsArea] 领地回读失败，进入保护锁定模式：{restore}"));
                self.error = Some(restore);
            }
        }
        mod_api::log_info(&format!("[PurtmarsArea] 领地保存失败：{error}"));
    }

    pub fn change<T>(
        &mut self,
        edit: impl FnOnce(&mut AreaIndex, &Config) -> Result<T, String>,
    ) -> Result<T, String> {
        let config = self.ready()?;
        let mut candidate = self.index.clone();
        let result = edit(&mut candidate, config)?;
        let store = self.store.as_ref().ok_or("领地插件尚未加载")?;
        if let Err(error) = store.save(&candidate) {
            self.recover_failed_save(&error);
            return Err(format!("修改未完成：{error}"));
        }
        self.index = candidate;
        Ok(result)
    }

    pub fn validate_create(
        &self,
        actor: &Actor,
        dimension: &str,
        pos: Point,
        id: &str,
        height: std::ops::Range<i32>,
    ) -> Result<Area, String> {
        let config = self.ready()?;
        let world = self.world(dimension);
        let can_create = actor.named.create.unwrap_or_else(|| {
            config.settings.permission(actor.uuid, crate::permissions::CREATE, true)
        });
        if !can_create {
            return Err("没有创建领地的权限".into());
        }
        if !config.settings.enable_world.contains(world) {
            let allowed = if actor.named.create.is_some() {
                actor
                    .named
                    .world
                    .as_ref()
                    .is_some_and(|(queried, allowed)| queried == world && *allowed)
            } else {
                config.settings.permission(
                    actor.uuid,
                    &crate::permissions::world_node(world),
                    actor.operator,
                )
            };
            if !allowed {
                return Err("该世界不允许放置领地核心".into());
            }
        }
        let core = config.cores.get(id).ok_or("未知核心编号")?;
        let volume = core.volume(id, pos, &config.settings)?;
        if !height.contains(&volume.min[1]) || !height.contains(&volume.max[1]) {
            return Err("核心保护范围超出世界高度".into());
        }
        if self.index.overlaps(world, &volume) {
            return Err("核心保护范围不能与任何已有核心重叠，包括自己的领地".into());
        }
        let owned = self
            .index
            .areas
            .values()
            .filter(|a| a.is_owner(actor.uuid, &actor.name))
            .count();
        if !actor.admin(&config.settings) && owned >= config.settings.area_limit.max(0) as usize {
            return Err("领地数量达到上限".into());
        }
        // A name-based record ID avoids OS entropy and leaves the level RNG untouched.
        static SEQUENCE: AtomicU32 = AtomicU32::new(0);
        let area_id = loop {
            let serial = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let key = format!(
                "purtmarsarea:{}:{world}:{pos:?}:{}:{serial}",
                actor.uuid, self.clock_millis
            );
            let candidate = uuid::Builder::from_md5_bytes(md5::compute(key).0).into_uuid();
            if !self.index.areas.contains_key(&candidate) {
                break candidate;
            }
        };
        let mut area = Area::new(
            area_id,
            world.into(),
            Some(actor.uuid),
            actor.name.clone(),
            vec![volume],
        );
        area.flags.extend(
            Flag::ALL
                .iter()
                .map(|&flag| (flag, config.settings.default_for(flag))),
        );
        Ok(area)
    }

    pub fn remove_core(&mut self, area: Uuid, pos: Point) -> Result<(), String> {
        self.change(|index, _| {
            let mut area = index.remove(area).ok_or("领地已发生变化")?;
            let volume = area
                .volumes
                .iter()
                .position(|volume| volume.core_pos == pos)
                .ok_or("领地核心已发生变化")?;
            if volume == 0 && area.volumes.len() > 1 {
                return Err("请先拆除全部扩展核心".into());
            }
            area.volumes.remove(volume);
            if !area.volumes.is_empty() {
                // Paper reindexes the retained claim at the end after removing a secondary core.
                index.add(area)?;
            }
            Ok(())
        })
    }

    pub fn preview_expansion(
        &self,
        actor: &Actor,
        dimension: &str,
        height: std::ops::Range<i32>,
        selection: Expansion,
    ) -> Result<Volume, String> {
        let config = self.ready()?;
        let area = self.index.areas.get(&selection.area).ok_or("领地已发生变化")?;
        if !actor.manages(&config.settings, area) {
            return Err("只有领地主人或管理员可以扩建".into());
        }
        if area.world != self.world(dimension) {
            return Err("请前往领地所在维度再扩建".into());
        }
        let core = area.core(selection.core).ok_or("领地核心已发生变化")?;
        let expanded = core.expanded(
            selection.direction,
            config.settings.max_expansion_side_length,
            height,
        )?;
        if self
            .index
            .overlaps_except(&area.world, &expanded, Some((area.id, core.core_pos)))
        {
            return Err("扩建范围会与现有领地核心重叠".into());
        }
        Ok(expanded)
    }

    pub fn expand(
        &mut self,
        actor: &Actor,
        dimension: &str,
        height: std::ops::Range<i32>,
        selection: Expansion,
    ) -> Result<Volume, String> {
        let volume = self.preview_expansion(actor, dimension, height, selection)?;
        self.change(|index, _| {
            let order = index
                .areas
                .get_index_of(&selection.area)
                .ok_or("领地已发生变化")?;
            let mut area = index.remove(selection.area).ok_or("领地已发生变化")?;
            let target = area
                .volumes
                .iter_mut()
                .find(|v| v.core_pos == selection.core)
                .ok_or("领地核心已发生变化")?;
            *target = volume.clone();
            index.add(area)?;
            // Resizing a core in place keeps its position in the Paper area list.
            index.areas.move_index(index.areas.len() - 1, order);
            Ok(volume)
        })
    }

    pub fn import_legacy(&mut self, online: &[(Uuid, String)]) -> Result<usize, String> {
        let store = self.store.clone().ok_or("领地插件尚未加载")?;
        self.change(|index, config| {
            let count = store.import_legacy(index, &config.settings)?;
            for (uuid, name) in online {
                bind_legacy(index, *uuid, name);
            }
            Ok(count)
        })
    }

    pub fn remember(&mut self, uuid: Uuid, name: &str) -> Result<(), String> {
        if self.store.is_none() || !player_name(name) {
            return Ok(());
        }
        let key = name.to_ascii_lowercase();
        let identity = (uuid, name.to_owned());
        if self.known_players.get(&key) != Some(&identity) {
            self.known_players
                .retain(|entry, (id, _)| *id != uuid || entry == &key);
            self.known_players.insert(key.clone(), identity);
            if self.known_player_storage_ok
                && let Some(store) = &self.store
                && let Err(error) = store.save_known(&self.known_players)
            {
                mod_api::log_info(&format!("[PurtmarsArea] 无法保存玩家记录：{error}"));
            }
        }
        if self.error.is_none()
            && self.index.areas.values().any(|area| {
                (area.owner.is_none() && area.owner_name.eq_ignore_ascii_case(name))
                    || area.members.contains_key(&key)
            })
        {
            self.change(|index, _| {
                bind_legacy(index, uuid, name);
                Ok(())
            })?;
        }
        Ok(())
    }

    pub fn quit(&mut self, uuid: Uuid) {
        self.notices.remove(&uuid);
        // Delivery runs at tick end. A new login with the same UUID must not
        // receive the previous session's queued message.
        self.pending_notices.retain(|(player, _)| *player != uuid);
        self.occupations.remove(&uuid);
        self.clicked_cores.remove(&uuid);
        self.ruler_block_clicks.remove(&uuid);
        self.locked_block_clicks.remove(&uuid);
        self.pending_placements.remove(&uuid);
        self.menus.remove(&uuid);
        self.member_inputs.remove(&uuid);
    }

    pub fn member_key(area: &Area, name: &str) -> Result<String, String> {
        area.members
            .iter()
            .find(|(_, member)| member.name.eq_ignore_ascii_case(name))
            .map(|(key, _)| key.clone())
            .ok_or_else(|| "该玩家不是领地成员".into())
    }

    pub fn add_member(
        &mut self,
        host: &dyn mod_api::ServerHost,
        area_id: Uuid,
        actor: &Actor,
        name: &str,
    ) -> Result<(), String> {
        let config = self.ready()?;
        let area = self
            .index
            .areas
            .get(&area_id)
            .ok_or("领地已发生变化，请重新打开菜单")?;
        if !actor.manages(&config.settings, area) {
            return Err("只有领地主人或管理员可以管理".into());
        }
        if !player_name(name) {
            return Err("请输入有效的玩家名称".into());
        }
        let (uuid, name) = self
            .resolve_member(host, name)
            .ok_or("玩家必须曾经加入此服务器")?;
        self.change(|index, config| {
            let area = manager_area(index, area_id, actor, &config.settings)?;
            if area.is_owner(uuid, &name) || area.member(uuid, &name).is_some() {
                return Err("该玩家已是领地主人或成员".into());
            }
            if area.members.len() >= config.settings.member_limit.max(0) as usize {
                return Err("成员达到上限".into());
            }
            area.members.insert(
                uuid.to_string(),
                Member {
                    name,
                    flags: BTreeMap::new(),
                },
            );
            Ok(())
        })
    }
}

fn explosion_local_time(local_second: u32) -> String {
    let hours = local_second / 3_600;
    let minutes = local_second / 60 % 60;
    let seconds = local_second % 60;
    if seconds == 0 {
        format!("{hours:02}:{minutes:02}")
    } else {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    }
}

fn explosion_source_label(source_id: &str, entity_source: bool) -> String {
    // The registered vanilla names match the modern Paper enum spellings.
    // A custom registry ID has no corresponding Paper enum constant.
    let name = source_id
        .strip_prefix("minecraft:")
        .map_or_else(|| source_id.to_owned(), str::to_ascii_uppercase);
    if entity_source {
        name
    } else {
        format!("BLOCK:{name}")
    }
}

pub fn manager_area<'a>(
    index: &'a mut AreaIndex,
    id: Uuid,
    actor: &Actor,
    settings: &Settings,
) -> Result<&'a mut Area, String> {
    let area = index
        .areas
        .get_mut(&id)
        .ok_or("领地已发生变化，请重新打开菜单")?;
    if actor.manages(settings, area) {
        Ok(area)
    } else {
        Err("只有领地主人或管理员可以管理".into())
    }
}

fn bind_legacy(index: &mut AreaIndex, uuid: Uuid, name: &str) {
    let name_key = name.to_ascii_lowercase();
    let uuid_key = uuid.to_string();
    for area in index.areas.values_mut() {
        if area.owner.is_none() && area.owner_name.eq_ignore_ascii_case(name) {
            area.owner = Some(uuid);
        }
        if let Some(member) = area.members.shift_remove(&name_key) {
            area.members.entry(uuid_key.clone()).or_insert(member);
        }
    }
}
