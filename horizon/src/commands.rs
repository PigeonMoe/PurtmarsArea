use crate::{
    Mod, actor, block_position, cores, message,
    model::Flag,
    permissions,
    presentation::colored,
    service::{Service, manager_area},
};
use mod_api::{
    Command, CommandArgumentError, CommandArgumentKind, CommandArgumentType, CommandArgumentValue,
    CommandInvocation, CommandSender, CommandSource, CommandSuggestion,
    PlayerCommandLiteralsSentEvent, RunModCommandEvent, ServerHost, Suggestion, TabCompleteEvent,
    Text,
};

const ROOTS: [&str; 3] = ["purtmarsarea", "pa", "area"];
const COMPLETION_WORD: &str = "purtmarsarea:completion_word";
const SET_USAGE: &str = "/pa set 权限 true/false [成员]";
const RETIRED_OCCUPATION_COMMANDS: &[&str] = &["welcome", "farewell"];
const ADMIN: &[&str] = &[
    "item",
    "save",
    "load",
    "reload",
    "import",
    "mirror",
    "status",
    "settings",
    "explosions",
];

pub(super) struct CompletionWord;

impl CommandArgumentType for CompletionWord {
    fn kind(&self) -> CommandArgumentKind {
        CommandArgumentKind::Word
    }

    fn parse(&self, input: &str) -> Result<String, CommandArgumentError> {
        Ok(input.to_owned())
    }

    fn suggest(&self, _: Option<&CommandSender>, _: &str) -> Vec<CommandSuggestion> {
        // The server's tab_complete hook can read the current player and claim.
        Vec::new()
    }
}

pub fn register(commands: &mut Vec<Command>) {
    commands.push(Command::new("purtmarsarea life_menu <target:player>"));
    for root in ROOTS {
        for usage in [
            "",
            " help",
            " info",
            " list",
            " travel",
            " menu",
            " add <member:purtmarsarea:completion_word>",
            " remove <member:purtmarsarea:completion_word>",
            " set [flag:purtmarsarea:completion_word] [allowed:purtmarsarea:completion_word] [member:purtmarsarea:completion_word] [extra:text]",
            " name <name:text>",
            " welcome [message:text]",
            " farewell [message:text]",
        ] {
            commands.push(Command::new(&format!("{root}{usage}")));
        }
        for usage in [
            "save",
            "reload",
            "load",
            "import",
            "mirror",
            "explosions",
            "status",
            "settings",
            "item [core:purtmarsarea:completion_word] [target:purtmarsarea:completion_word] [count:purtmarsarea:completion_word] [extra:text]",
        ] {
            commands.push(Command::new(&format!("{root} {usage}")));
        }
    }
}

pub fn hide_literals(
    modification: &Mod,
    host: &dyn ServerHost,
    event: &mut PlayerCommandLiteralsSentEvent<'_>,
) {
    let admin = permissions::command_tree_admin(modification, host, event.player, event.permission);
    for root in ROOTS {
        for hidden in RETIRED_OCCUPATION_COMMANDS {
            event.hidden_literals.push(format!("{root} {hidden}"));
        }
        if !admin {
            for hidden in ADMIN {
                event.hidden_literals.push(format!("{root} {hidden}"));
            }
        }
    }
    event.hidden_literals.push("purtmarsarea life_menu".into());
}

fn visible_to_player(subcommand: &str, admin: bool) -> bool {
    subcommand != "life_menu"
        && !RETIRED_OCCUPATION_COMMANDS.contains(&subcommand)
        && (admin || !ADMIN.contains(&subcommand))
}

pub fn complete(modification: &Mod, host: &dyn ServerHost, event: &mut TabCompleteEvent<'_>) {
    let [start, end] = event.range;
    let Some(before) = event.command.get(..start) else {
        return;
    };
    let Some(prefix) = event.command.get(start..end) else {
        return;
    };
    let mut words = before.split_whitespace();
    if !words.next().is_some_and(|root| ROOTS.contains(&root)) {
        return;
    }
    let Some(player) = host.player(event.player) else {
        return;
    };
    let Some(actor) = permissions::admin_actor(modification, host, player) else {
        return;
    };
    let admin = actor.named.admin == Some(true);
    let service = modification.service();
    let Some(subcommand) = words.next().map(str::to_ascii_lowercase) else {
        event
            .suggestions
            .retain(|suggestion| visible_to_player(&suggestion.text, admin));
        return;
    };
    if !visible_to_player(&subcommand, admin) {
        event.suggestions.clear();
        return;
    }
    let Some(config) = service.config.as_ref() else {
        return;
    };
    let choices: Vec<String> = match (subcommand.as_str(), words.count()) {
        ("item", 0) => config.cores.keys().cloned().collect(),
        ("add", 0) | ("item", 1) => host
            .players()
            .server_players()
            .into_iter()
            .filter_map(|player| player.name(host))
            .collect(),
        ("set", 0) => Flag::ALL
            .iter()
            .copied()
            .filter(|flag| !config.settings.ignore_flags.contains(flag))
            .map(|flag| flag.key().into())
            .collect(),
        ("set", 1) => vec!["true".into(), "false".into()],
        ("remove", 0) | ("set", 2) => {
            let Some(dimension) = player.dimension(host) else {
                return;
            };
            let Some(pos) = player.entity().position(host).map(block_position) else {
                return;
            };
            let Some(area) = service.at(&dimension.to_string(), pos) else {
                return;
            };
            if !actor.manages(&config.settings, area) {
                return;
            }
            area.members
                .values()
                .map(|member| member.name.clone())
                .collect()
        }
        _ => return,
    };
    let prefix = prefix.to_lowercase();
    event.suggestions.clear();
    event.suggestions.extend(
        choices
            .into_iter()
            .filter(|choice| choice.to_lowercase().starts_with(&prefix))
            .map(|choice| Suggestion::new((start, end), choice)),
    );
}

pub fn belongs_to_us(literals: &[String]) -> bool {
    literals
        .first()
        .is_some_and(|name| ROOTS.contains(&name.as_str()))
}

pub fn run(
    modification: &Mod,
    host: &mut dyn ServerHost,
    event: &RunModCommandEvent<'_>,
) -> Result<Vec<Text>, String> {
    let command = event.command;
    let subcommand = command.literals.get(1).map(String::as_str).unwrap_or("");
    if RETIRED_OCCUPATION_COMMANDS.contains(&subcommand) {
        return Err("占领提示采用固定样式，自动显示实际领地主人".into());
    }
    let (player_actor, admin) = match *event.source {
        CommandSource::Player { player, .. } => {
            let actor = permissions::admin_actor(modification, host, player);
            let admin = actor
                .as_ref()
                .is_some_and(|actor| actor.named.admin == Some(true));
            (actor, admin)
        }
        _ => (None, event.source.permission().level() > 0),
    };
    let mut service = modification.service();
    if ADMIN.contains(&subcommand) && !admin {
        return Err("需要管理员权限".into());
    }
    let reply = match subcommand {
        "" | "help" => {
            let mut lines = vec![
                colored("领地管理 ", "yellow").append(colored(
                    "/pa info | menu | list | add 玩家 | remove 玩家",
                    "white",
                )),
                colored("/pa set 权限 true/false [成员] | name 名称", "white"),
            ];
            if admin {
                lines.push(colored("管理：/pa item 核心编号 [在线玩家] [数量] | save | reload | import | mirror | status | settings | explosions", "gray"));
            }
            lines.push(colored("领地传送 /pa travel", "white"));
            return Ok(lines);
        }
        "status" => {
            let count = service.index.areas.len();
            match &service.error {
                Some(error) => format!("Horizon | 领地 {count} | 保护锁定：{error}"),
                None if service.store.is_some() => format!("Horizon | 领地 {count} | 正常"),
                None => format!("Horizon | 领地 {count} | 未加载"),
            }
        }
        "settings" => {
            let config = service.ready()?;
            let settings = &config.settings;
            let particle = settings.particle.effective();
            let lines = [
                format!(
                    "已启用世界 {} 个，领地上限 {} 个，单个领地成员上限 {} 人",
                    settings.enable_world.len(),
                    settings.area_limit.max(0),
                    settings.member_limit.max(0),
                ),
                format!(
                    "成员输入时限 {} 秒，水平扩建边长上限 {} 格",
                    settings.member_input_timeout.clamp(5, 300),
                    settings.max_expansion_side_length,
                ),
                format!(
                    "边界粒子每 {} 秒刷新，范围 {} 格，间距 {} 格，每人每轮上限 {} 个",
                    particle.period, particle.range, particle.distance, particle.budget,
                ),
            ];
            return Ok(lines.into_iter().map(message).collect());
        }
        "mirror" => {
            let mut lines = vec!["保护拦截计数（本次启动）：".into()];
            lines.extend(
                service
                    .denials
                    .iter()
                    .map(|(flag, count)| format!("{}: {count}", flag.title())),
            );
            return Ok(lines.into_iter().map(message).collect());
        }
        "explosions" => {
            let mut lines = vec!["最近 10 次爆炸（本次启动，新到旧）：".into()];
            if service.explosions.is_empty() {
                lines.push("尚未收到爆炸方块事件".into());
            } else {
                lines.extend(service.explosions.iter().cloned());
            }
            return Ok(lines.into_iter().map(message).collect());
        }
        "save" => {
            service.save()?;
            "领地数据已保存".into()
        }
        "load" | "reload" => {
            let loaded = service.reload(|config| cores::validate(host, config));
            drop(service);
            match loaded {
                Ok(()) => {
                    host.commands().refresh_commands();
                    "配置与领地数据已载入".into()
                }
                Err(error) => {
                    mod_api::log_info(&format!("[PurtmarsArea] 领地加载失败，进入保护锁定模式：{error}"));
                    "载入失败，系统已保护锁定，请查看日志".into()
                }
            }
        }
        "import" => {
            let online: Vec<_> = host
                .players()
                .server_players()
                .into_iter()
                .filter_map(|player| actor(host, player).map(|actor| (actor.uuid, actor.name)))
                .collect();
            service.import_legacy(&online)?;
            "旧数据已导入，原文件保留在 legacy-save".into()
        }
        "item" => {
            let config = service.ready()?;
            let usage = "/pa item 核心编号 [在线玩家] [数量]";
            let id = match string(command, "core") {
                Some(id) if string(command, "extra").is_none() => id,
                _ => return Err(usage.into()),
            };
            let target = match string(command, "target") {
                Some(name) => host.players().player_by_name(name).ok_or("玩家不在线")?,
                None => match *event.source {
                    CommandSource::Player { player, .. } => player,
                    _ => return Err("该命令只能由玩家执行".into()),
                },
            };
            let count = string(command, "count").map_or(Ok(1), |input| {
                input
                    .parse::<i32>()
                    .map_err(|_| format!("For input string: \"{input}\""))
            })?;
            if !(1..=64).contains(&count) {
                return Err("数量必须为 1..64".into());
            }
            let core = config
                .cores
                .get(id)
                .ok_or_else(|| format!("未知核心：{id}"))?;
            let stack = cores::build(host, &core.item, id, count as u32, false)?;
            let name = target.name(host).ok_or("玩家不在线")?;
            drop(service);
            cores::give_naturally(host, target, stack)?;
            format!("已给予 {name} 核心 ×{count}")
        }
        _ => {
            if subcommand == "set"
                && (string(command, "flag").is_none()
                    || string(command, "allowed").is_none()
                    || string(command, "extra").is_some())
            {
                return Err(SET_USAGE.into());
            }
            if subcommand == "info" {
                service.ready()?;
            }
            let CommandSource::Player { player, .. } = *event.source else {
                return Err("该命令只能由玩家执行".into());
            };
            let actor = player_actor.as_ref().ok_or("无法读取玩家身份")?;
            let dimension = player.dimension(host).ok_or("无法读取当前维度")?;
            let pos = player
                .entity()
                .position(host)
                .map(block_position)
                .ok_or("无法读取玩家坐标")?;
            let config = service.ready()?;
            let area = service
                .at(&dimension.to_string(), pos)
                .ok_or("当前位置没有领地")?;
            let area_id = area.id;
            if !actor.manages(&config.settings, area) && subcommand != "info" {
                return Err("只有领地主人或管理员可以管理".into());
            }
            match subcommand {
                "info" => {
                    let v = &area.volumes[0];
                    return Ok(vec![
                        info_heading(
                            host,
                            &format!("{} | 主人 {} | ID {}", area.name, area.owner_name, area.id),
                        ),
                        colored(
                            &format!(
                                "核心 {} {},{},{} | 大小 {}×{}×{}",
                                area.world,
                                v.core_pos[0],
                                v.core_pos[1],
                                v.core_pos[2],
                                v.max[0] - v.min[0] + 1,
                                v.max[1] - v.min[1] + 1,
                                v.max[2] - v.min[2] + 1
                            ),
                            "gray",
                        ),
                        colored(
                            &format!(
                                "主核心边界 X {}..{} | Y {}..{} | Z {}..{}",
                                v.min[0], v.max[0], v.min[1], v.max[1], v.min[2], v.max[2]
                            ),
                            "gray",
                        ),
                        colored(
                            &format!(
                                "成员：{} | 扩展 {}",
                                area.members
                                    .values()
                                    .map(|member| member.name.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", "),
                                area.volumes.len() - 1
                            ),
                            "gray",
                        ),
                    ]);
                }
                "add" => {
                    let name = string(command, "member").ok_or("缺少玩家名称")?;
                    service.add_member(host, area_id, actor, name)?;
                    "成员已更新".into()
                }
                "remove" => {
                    let name = string(command, "member").ok_or("缺少玩家名称")?;
                    service.change(|index, config| {
                        let area = manager_area(index, area_id, actor, &config.settings)?;
                        let key = Service::member_key(area, name)?;
                        area.members.shift_remove(&key);
                        Ok(())
                    })?;
                    "成员已更新".into()
                }
                "set" => {
                    let flag = Flag::parse(string(command, "flag").ok_or(SET_USAGE)?)?;
                    let member = string(command, "member");
                    if config.settings.ignore_flags.contains(&flag) {
                        return Err("管理员已锁定该权限".into());
                    }
                    if member.is_some() && !flag.personal() {
                        return Err("环境权限不能单独设置给成员".into());
                    }
                    let value = match string(command, "allowed")
                        .map(str::to_ascii_lowercase)
                        .as_deref()
                    {
                        Some("true") => true,
                        Some("false") => false,
                        _ => return Err("权限值只能为 true 或 false".into()),
                    };
                    service.change(|index, config| {
                        let area = manager_area(index, area_id, actor, &config.settings)?;
                        if let Some(name) = member {
                            let key = Service::member_key(area, name)?;
                            area.members
                                .get_mut(&key)
                                .ok_or("成员已发生变化")?
                                .flags
                                .insert(flag, value);
                        } else {
                            area.flags.insert(flag, value);
                        }
                        Ok(())
                    })?;
                    format!("已设置 {}：{value}", flag.title())
                }
                "name" => {
                    let name = string(command, "name")
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .ok_or("/pa name 名称")?;
                    if name.encode_utf16().count() > 32 {
                        return Err("内容过长".into());
                    }
                    service.change(|index, config| {
                        manager_area(index, area_id, actor, &config.settings)?.name = name.into();
                        Ok(())
                    })?;
                    "领地名称已更新".into()
                }
                _ => return Err("未知领地命令".into()),
            }
        }
    };
    Ok(vec![message(reply)])
}

fn info_heading(host: &dyn ServerHost, line: &str) -> Text {
    if !line.contains(['&', '§']) {
        return message(line);
    }
    let mut chars = line.chars().peekable();
    let mut legacy = String::from("§e[PurtmarsArea] §f");
    while let Some(c) = chars.next() {
        if c == '&'
            && chars
                .peek()
                .is_some_and(|code| "0123456789abcdefklmnorx".contains(code.to_ascii_lowercase()))
        {
            legacy.push('§');
            legacy.push(chars.next().unwrap().to_ascii_lowercase());
        } else {
            legacy.push(c);
        }
    }
    host.text_from_legacy(&legacy)
        .unwrap_or_else(|_| message(line))
}

pub fn string<'a>(command: &'a CommandInvocation, key: &str) -> Option<&'a str> {
    match command.argument(key) {
        Some(CommandArgumentValue::String(value)) => Some(value),
        Some(CommandArgumentValue::Custom { kind, value }) if kind == COMPLETION_WORD => {
            Some(value)
        }
        _ => None,
    }
}
