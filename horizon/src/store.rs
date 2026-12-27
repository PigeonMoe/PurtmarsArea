use crate::defaults::DEFAULT_CONFIG;
use crate::model::{
    Area, AreaIndex, Flag, Member, Point, Rules, Volume, player_name, required_text, stored_rules,
};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
mod files;
mod paper;
pub use files::Store;
use uuid::Uuid;

pub type KnownPlayers = BTreeMap<String, (Uuid, String)>;

pub const STARTER_CORE: &str = "starter";
const PAPER_WORLDS: [(&str, &str); 3] = [
    ("minecraft:overworld", "world"),
    ("minecraft:the_nether", "world_nether"),
    ("minecraft:the_end", "world_the_end"),
];

#[derive(Deserialize)]
pub struct Config {
    #[serde(rename = "Settings")]
    pub settings: Settings,
    #[serde(rename = "Cores")]
    pub cores: BTreeMap<String, Core>,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Settings {
    pub enable_world: BTreeSet<String>,
    #[serde(deserialize_with = "paper_int::<100, _>")]
    pub member_limit: i32,
    #[serde(deserialize_with = "paper_int::<60, _>")]
    pub member_input_timeout: i32,
    pub particle: Particle,
    pub permission_nodes: BTreeMap<Uuid, BTreeMap<String, bool>>,
    #[serde(deserialize_with = "paper_int::<10, _>")]
    pub area_limit: i32,
    #[serde(deserialize_with = "paper_int::<128, _>")]
    pub max_radius: i32,
    #[serde(deserialize_with = "paper_int::<256, _>")]
    pub max_side_length: i32,
    pub max_expansion_side_length: i32,
    pub claim_world: BTreeMap<String, BTreeSet<Flag>>,
    pub ignore_flags: BTreeSet<Flag>,
    pub flags: Rules,
    pub world_aliases: BTreeMap<String, String>,
    #[serde(skip)]
    paper_worlds: BTreeMap<&'static str, &'static str>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enable_world: BTreeSet::from(["world".into()]),
            member_limit: 100,
            member_input_timeout: 60,
            particle: Particle::default(),
            permission_nodes: BTreeMap::new(),
            area_limit: 10,
            max_radius: 128,
            max_side_length: 256,
            max_expansion_side_length: 64,
            claim_world: BTreeMap::new(),
            ignore_flags: BTreeSet::from([Flag::Teleport]),
            flags: Rules::new(),
            world_aliases: BTreeMap::new(),
            paper_worlds: BTreeMap::from(PAPER_WORLDS),
        }
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Particle {
    #[serde(deserialize_with = "paper_int::<2, _>")]
    pub period: i32,
    pub distance: f64,
    pub range: f64,
    #[serde(deserialize_with = "paper_int::<500, _>")]
    pub budget: i32,
}

// Bukkit MemorySection.getInt(path, fallback) narrows Numbers via intValue().
fn paper_int<'de, const DEFAULT: i32, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<i32, D::Error> {
    let value = serde_yaml_ng::Value::deserialize(input)?;
    Ok(match value {
        serde_yaml_ng::Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                integer as i32
            } else if let Some(integer) = number.as_u64() {
                integer as i32
            } else {
                number.as_f64().map_or(DEFAULT, |decimal| decimal as i32)
            }
        }
        _ => DEFAULT,
    })
}
impl Particle {
    pub fn effective(&self) -> Self {
        Self {
            period: self.period.max(1),
            distance: self.distance.max(0.5),
            range: self.range.clamp(1.0, 128.0),
            budget: self.budget.clamp(0, 2000),
        }
    }
}

impl Default for Particle {
    fn default() -> Self {
        Self {
            period: 2,
            distance: 1.5,
            range: 50.0,
            budget: 500,
        }
    }
}

impl Settings {
    pub fn permission(&self, uuid: Uuid, node: &str, default: bool) -> bool {
        let Some(nodes) = self.permission_nodes.get(&uuid) else {
            return default;
        };
        let canonical = node.to_lowercase();
        nodes
            .get(&canonical)
            .copied()
            .or_else(|| {
                nodes.iter()
                    .filter(|(key, _)| key.to_lowercase() == canonical)
                    .map(|(_, &value)| value)
                    .reduce(|left, right| left && right)
            })
            .unwrap_or(default)
    }

    pub fn default_for(&self, flag: Flag) -> bool {
        self.flags
            .get(&flag)
            .copied()
            .unwrap_or_else(|| flag.default_value())
    }

    // A user-defined alias replaces only its own dimension. Never reuse a
    // Paper world explicitly assigned to another dimension as a default.
    pub fn implicit_worlds(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        PAPER_WORLDS.into_iter().filter(|&(id, paper)| {
            !self.world_aliases.contains_key(id)
                && !self.world_aliases.values().any(|world| world == paper)
        })
    }

    // A partial WorldAliases table used to leave every omitted dimension
    // keyed by its literal ID. Keep its data and policy together. If there
    // are two possible archives, don't guess which one to leave unprotected.
    fn bind_worlds(&mut self, index: &AreaIndex) -> Result<(), String> {
        let mut defaults = BTreeMap::new();
        for (id, paper) in self.implicit_worlds() {
            let has = |world: &str| index.areas.values().any(|a| a.world == world);
            let policy = |world: &str| {
                let node = crate::permissions::world_node(world);
                self.claim_world
                    .get(world)
                    .is_some_and(|flags| !flags.is_empty())
                    || self
                        .permission_nodes
                        .values()
                        .any(|entries| entries.keys().any(|name| name.eq_ignore_ascii_case(&node)))
            };
            let raw = has(id) || self.enable_world.contains(id) || policy(id);
            if raw && !self.world_aliases.values().any(|world| world == id) {
                if has(paper) || policy(paper) {
                    return Err(format!(
                        "世界 {id} 和 {paper} 都有领地或规则，请在 Settings.WorldAliases 中明确指定存档名称"
                    ));
                }
            } else {
                defaults.insert(id, paper);
            }
        }
        self.paper_worlds = defaults;
        Ok(())
    }

    pub fn world<'a>(&'a self, dimension: &'a str) -> &'a str {
        self.world_aliases
            .get(dimension)
            .map(String::as_str)
            .or_else(|| self.paper_worlds.get(dimension).copied())
            .unwrap_or(dimension)
    }
}

#[derive(Clone, Deserialize)]
pub struct Item {
    #[serde(default = "default_material")]
    pub material: String,
    #[serde(default = "default_name")]
    pub name: String,
    #[serde(default)]
    pub lore: Vec<String>,
    #[serde(default)]
    pub shiny: bool,
}

#[derive(Deserialize)]
pub struct Core {
    dimensions: Option<Axes>,
    size: Option<Axes>,
    #[serde(flatten)]
    pub item: Item,
    drop: Option<Item>,
}

#[derive(Clone, Copy, Deserialize)]
struct Axes {
    #[serde(deserialize_with = "paper_int::<0, _>")]
    x: i32,
    #[serde(deserialize_with = "paper_int::<0, _>")]
    y: i32,
    #[serde(deserialize_with = "paper_int::<0, _>")]
    z: i32,
}

impl Axes {
    fn array(self) -> Point {
        [self.x, self.y, self.z]
    }
}

impl Core {
    fn starter() -> Self {
        Self {
            dimensions: Some(Axes { x: 4, y: 4, z: 4 }),
            size: None,
            item: Item {
                material: default_material(),
                name: "&e初始领地核心".into(),
                lore: vec![
                    "&7保护范围：4×4×4".into(),
                    "&7放置后创建领地，右键管理或扩建".into(),
                ],
                shiny: true,
            },
            drop: None,
        }
    }

    pub fn drop_item(&self) -> std::borrow::Cow<'_, Item> {
        self.drop.as_ref().map_or_else(
            || {
                std::borrow::Cow::Owned(Item {
                    material: "GHAST_TEAR".into(),
                    name: format!("&7破碎的{}", crate::cores::plain_color(&self.item.name)),
                    lore: Vec::new(),
                    shiny: false,
                })
            },
            std::borrow::Cow::Borrowed,
        )
    }

    pub fn volume(&self, id: &str, pos: Point, settings: &Settings) -> Result<Volume, String> {
        match (self.dimensions, self.size) {
            (Some(dims), None)
                if id == STARTER_CORE || dims.array().iter().all(|v| *v <= settings.max_side_length) =>
            {
                Volume::sized(pos, dims.array(), id.into())
            }
            (None, Some(size)) if size.array().iter().all(|v| *v <= settings.max_radius) => {
                Volume::legacy(pos, size.array(), id.into())
            }
            _ => Err(format!("核心 {id} 的 dimensions/size 配置无效")),
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Snapshot<V> {
    #[serde(deserialize_with = "paper_int::<0, _>")]
    schema: i32,
    #[serde(
        deserialize_with = "paper::unique_areas",
        bound(deserialize = "V: Deserialize<'de>")
    )]
    areas: IndexMap<Uuid, StoredArea<V>>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
struct StoredArea<V> {
    #[serde(deserialize_with = "required_text")]
    world: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_uuid: Option<Uuid>,
    #[serde(deserialize_with = "required_text")]
    owner_name: String,
    name: Option<String>,
    welcome: Option<String>,
    farewell: Option<String>,
    volumes: Vec<V>,
    #[serde(
        default,
        deserialize_with = "stored_rules",
        skip_serializing_if = "Rules::is_empty"
    )]
    flags: Rules,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    members: IndexMap<String, Member>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
struct Absolute {
    #[serde(deserialize_with = "paper::coordinate")]
    x: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    y: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    z: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    min_x: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    min_y: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    min_z: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    max_x: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    max_y: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    max_z: i32,
    #[serde(default = "default_core", deserialize_with = "read_core")]
    core: String,
}

#[derive(Deserialize)]
struct Radius {
    #[serde(deserialize_with = "paper::coordinate")]
    x: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    y: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    z: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    rx: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    ry: i32,
    #[serde(deserialize_with = "paper::coordinate")]
    rz: i32,
    #[serde(default = "default_core", deserialize_with = "read_core")]
    core: String,
}

#[derive(Deserialize)]
struct LegacyArea {
    #[serde(deserialize_with = "required_text")]
    owner: String,
    size: Axes,
    #[serde(default, deserialize_with = "paper_int::<0, _>")]
    index: i32,
    #[serde(default, deserialize_with = "stored_rules")]
    flags: Rules,
    #[serde(default)]
    members: IndexMap<String, LegacyMember>,
}

#[derive(Deserialize)]
#[serde(transparent)]
struct LegacyMember(#[serde(deserialize_with = "stored_rules")] Rules);

fn default_material() -> String {
    "WHITE_STAINED_GLASS".into()
}
fn default_name() -> String {
    "领地核心".into()
}

fn default_core() -> String {
    "0".into()
}

fn read_core<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(input)?.unwrap_or_else(default_core))
}

fn decode<T: serde::de::DeserializeOwned>(contents: &str) -> Result<T, String> {
    serde_yaml_ng::from_str(contents).map_err(|err| err.to_string())
}

fn decode_snapshot<V>(
    raw: Snapshot<V>,
    convert: impl Fn(V) -> Result<Volume, String>,
) -> Result<AreaIndex, String> {
    let mut index = AreaIndex::default();
    for (id, record) in raw.areas {
        let volumes = record
            .volumes
            .into_iter()
            .map(&convert)
            .collect::<Result<Vec<_>, _>>()?;
        if volumes.is_empty() || volumes.len() > 257 {
            return Err(format!("无效领地存档：{id}"));
        }
        let mut area = Area::new(
            id,
            record.world,
            record.owner_uuid,
            record.owner_name,
            volumes,
        );
        area.name = record.name.unwrap_or(area.name);
        area.welcome = record.welcome.unwrap_or(area.welcome);
        area.farewell = record.farewell.unwrap_or(area.farewell);
        area.flags = record.flags;
        area.members = record.members;
        index.add(area)?;
    }
    Ok(index)
}

pub fn parse(contents: &str) -> Result<AreaIndex, String> {
    #[derive(Deserialize)]
    struct Header {
        #[serde(deserialize_with = "paper_int::<0, _>")]
        schema: i32,
    }

    let contents = paper::document(contents)?;
    match decode::<Header>(&contents)?.schema {
        2 => decode_snapshot(decode::<Snapshot<Radius>>(&contents)?, |v| {
            Volume::legacy([v.x, v.y, v.z], [v.rx, v.ry, v.rz], v.core)
        }),
        3 => decode_snapshot(decode::<Snapshot<Absolute>>(&contents)?, |v| {
            Volume::new(
                [v.x, v.y, v.z],
                [v.min_x, v.min_y, v.min_z],
                [v.max_x, v.max_y, v.max_z],
                v.core,
            )
        }),
        version => Err(format!("不支持的领地数据版本：{version}")),
    }
}

impl Store {
    pub fn initialise_config(&self) -> Result<(), String> {
        if self.read("config.yml")?.is_none() {
            self.write("config.yml", DEFAULT_CONFIG.as_bytes())?;
        }
        Ok(())
    }

    pub fn config(&self) -> Result<Config, String> {
        let contents = self
            .read("config.yml")?
            .unwrap_or_else(|| DEFAULT_CONFIG.into());
        let mut config: Config = decode(&paper::document(&contents)?)?;
        config.settings.max_radius = config.settings.max_radius.min(128);
        config.settings.max_side_length = config.settings.max_side_length.min(256);
        if config.cores.is_empty()
            || !(1..=128).contains(&config.settings.max_radius)
            || !(1..=256).contains(&config.settings.max_side_length)
            || !(4..=256).contains(&config.settings.max_expansion_side_length)
            || config
                .settings
                .world_aliases
                .values()
                .any(|world| world.trim().is_empty())
        {
            return Err("核心配置无效".into());
        }
        for (id, core) in &config.cores {
            if id == STARTER_CORE {
                continue;
            }
            core.volume(id, [0; 3], &config.settings)?;
            if std::iter::once(&core.item)
                .chain(&core.drop)
                .any(|item| item.material.is_empty() || item.name.is_empty())
            {
                return Err(format!("核心 {id} 的物品配置无效"));
            }
        }
        config.cores.insert(STARTER_CORE.into(), Core::starter());
        Ok(config)
    }

    pub fn load_known(&self) -> Result<KnownPlayers, String> {
        self.read("known-players.yml")?
            .map_or_else(|| Ok(KnownPlayers::new()), |content| decode(&content))
    }

    pub fn save_known(&self, players: &KnownPlayers) -> Result<(), String> {
        let data = serde_yaml_ng::to_string(players).map_err(|err| err.to_string())?;
        self.write("known-players.yml", data.as_bytes())
    }

    pub fn migrated_players(&self) -> Result<KnownPlayers, String> {
        let Some(json) = self.read("verified-players.json")? else {
            return Ok(KnownPlayers::new());
        };
        let players: KnownPlayers = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        if players
            .iter()
            .any(|(key, (_, name))| !player_name(name) || key != &name.to_ascii_lowercase())
        {
            return Err("迁移玩家记录无效".into());
        }
        Ok(players)
    }

    pub fn load(&self) -> Result<AreaIndex, String> {
        match self.read("areas.yml")? {
            Some(contents) => parse(&contents),
            None if self.read("areas.yml.bak")?.is_some() => {
                Err("仅找到 areas.yml.bak，请先核实并恢复 areas.yml".into())
            }
            None => Ok(AreaIndex::default()),
        }
    }

    pub fn load_worlds(&self, settings: &mut Settings) -> Result<AreaIndex, String> {
        let index = self.load()?;
        settings.bind_worlds(&index)?;
        Ok(index)
    }

    pub fn save(&self, index: &AreaIndex) -> Result<(), String> {
        let areas = index
            .areas
            .iter()
            .map(|(id, area)| {
                let volumes = area
                    .volumes
                    .iter()
                    .map(|v| Absolute {
                        x: v.core_pos[0],
                        y: v.core_pos[1],
                        z: v.core_pos[2],
                        min_x: v.min[0],
                        min_y: v.min[1],
                        min_z: v.min[2],
                        max_x: v.max[0],
                        max_y: v.max[1],
                        max_z: v.max[2],
                        core: v.core.clone(),
                    })
                    .collect();
                (
                    *id,
                    StoredArea {
                        world: area.world.clone(),
                        owner_uuid: area.owner,
                        owner_name: area.owner_name.clone(),
                        name: Some(area.name.clone()),
                        welcome: Some(area.welcome.clone()),
                        farewell: Some(area.farewell.clone()),
                        volumes,
                        flags: area.flags.clone(),
                        members: area.members.clone(),
                    },
                )
            })
            .collect();
        let yaml =
            serde_yaml_ng::to_string(&Snapshot { schema: 3, areas }).map_err(|e| e.to_string())?;
        if let Some(original) = self.read("areas.yml")? {
            self.write("areas.yml.bak", original.as_bytes())?;
        }
        self.write("areas.yml", yaml.as_bytes())
    }

    pub fn import_legacy(
        &self,
        index: &mut AreaIndex,
        settings: &Settings,
    ) -> Result<usize, String> {
        let mut legacy = Vec::new();
        for name in self.legacy_names()? {
            let Some(world) = name.strip_suffix(".yml") else {
                continue;
            };
            if world.trim().is_empty() {
                return Err("无效旧世界名称".into());
            }
            let yaml = self
                .read(&format!("legacy-save/{name}"))?
                .ok_or("旧世界文件已移除")?;
            let records: IndexMap<String, LegacyArea> = decode(&paper::document(&yaml)?)?;
            for (location, record) in records {
                let id = legacy_id(world, &location);
                let pos = location
                    .trim_end_matches(',')
                    .split(',')
                    .map(str::parse::<i32>)
                    .collect::<Result<Vec<_>, _>>()
                    .ok()
                    .and_then(|parts| parts.try_into().ok())
                    .ok_or_else(|| format!("无效旧坐标：{location}"))?;
                let volume = Volume::legacy(pos, record.size.array(), record.index.to_string())?;
                let mut area = Area::new(id, world.into(), None, record.owner, vec![volume]);
                area.flags = record.flags;
                for (name, LegacyMember(flags)) in record.members {
                    // The legacy key becomes a required name in the saved snapshot.
                    if name.trim().is_empty() {
                        return Err(format!("旧领地 {world} {location} 的成员名不能为空"));
                    }
                    area.members
                        .insert(name.to_lowercase(), Member { name, flags });
                }
                legacy.push(area);
            }
        }
        let mut imported = 0;
        for mut area in legacy {
            if index.areas.contains_key(&area.id) {
                continue;
            }
            for (id, paper) in settings.implicit_worlds() {
                if (area.world == id || area.world == paper) && area.world != settings.world(id) {
                    return Err(format!(
                        "旧世界 {} 与当前映射不符，请核对 Settings.WorldAliases 后再导入",
                        area.world
                    ));
                }
            }
            for &flag in Flag::ALL {
                area.flags
                    .entry(flag)
                    .or_insert_with(|| settings.default_for(flag));
            }
            index.add(area)?;
            imported += 1;
        }
        Ok(imported)
    }
}

fn legacy_id(world: &str, pos: &str) -> Uuid {
    let mut digest = md5::compute(format!("{world}:{pos}")).0;
    digest[6] = digest[6] & 0x0f | 0x30;
    digest[8] = digest[8] & 0x3f | 0x80;
    Uuid::from_bytes(digest)
}
