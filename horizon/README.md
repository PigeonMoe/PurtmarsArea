# PurtmarsArea for Horizon 26.4.1

`2.1.1-horizon.41` 是服务端 WASM 插件。可单独使用，也可和 Slimefun 共用一份标准库。客户端无需安装。Paper 26.2 的 JAR 仅供原平台使用。

## .41 可选领地菜单样式

启用 [PigeonMoe 26.4.1 可选资源包](https://github.com/PigeonMoe/horizon/releases/tag/pigeonmoe-server-pack-547e6726) 后，领地传送和管理菜单会按实际行数加载面板。未加载时使用原版容器，中文标题、权限、物品消耗与传送检查保持不变。插件只在容器标题前附加一个带空回退文本的翻译组件。无需安装客户端模组或其他服务端插件。

领地物品配置允许空白行和仅有颜色代码的说明行。生成这类行时保留空文本，省略原版客户端无法解码的空 `extra` 列表。

## .40 边界粒子、会话和管理面板

使用 [Horizon 26.4.1 `c8b7d8257`](https://github.com/PigeonMoe/horizon/commit/c8b7d8257aa9cdf587b5e12afa2b4fe3428c4f66) 的 SDK。和 Slimefun `0.1.0-dev.100` 同服时，引擎旁只放一份本次发布的 `horizon-wasm-std.wasm`。先停服并备份实例目录，首次从原生插件升级请按下文迁移。已使用 WASM 的实例保留现有配置与数据。

- 与 Paper 的定时任务一致，先按到核心的三维距离与较大的水平半径筛选，再计算边界。使用扩建标尺主动预览时仍直接检查边线。重载后按实际生效的周期、间距、可见距离和数量上限绘制。
- 同类提示需间隔超过一秒。玩家退出时清除该玩家尚未送达的提示，其他在线玩家的待发消息照常送达。
- 管理员在游戏内执行 `/pa settings` 或在 Panel 点击「运行配置」，可检查领地和扩建上限、成员输入时限以及边界粒子参数。更新配置前请备份，确认重载成功后再检查生效值。

## .39 纯服务端领地传送

`/pa travel` 和生活技能主菜单的领地传送都由服务端打开原版容器，标题使用普通文本。移除旧生活技能界面扩展识别的标题标记。领地选择、传送符消耗、成员权限和保存格式不变。可在没有生活技能插件的服务器上独立使用。

## .38 核心返还和矿机运行权限

使用 [Horizon 26.4.1 `4b42c2e0e`](https://github.com/PigeonMoe/horizon/commit/4b42c2e0e55fa70662ed3ee2d51b741925c97535) 和配套的 WASM 标准库。SDK 接口基准仍为 `c7edf210c`。升级前停服并备份整个实例，包括世界、玩家存档和插件数据。

- 生存玩家放置核心时先确认可以暂存返还记录。若领地保存失败，插件会核对放置位置和方块状态，成功撤销后返还一件带原有组件的核心。返还不再依赖地面掉落。创造模式只撤销方块。方块已被替换或无法安全撤销时不会再发一件，请管理员按提示核对现场和背包。
- 返还记录保存在玩家档案的 `PlayerPersisted/purtmarsarea:pending_core_refund`。游戏扣除手持物品后，在服务器刻末尝试放入背包。空间不足或写入失败时每 20 刻重试，重新登录后也会检查。取回前不能再放置核心。请腾出一个背包格，不要手动删除记录。回退旧版前先让玩家取回待返还的核心。
- 和 [Slimefun dev.93](https://github.com/PigeonMoe/Slimefun/commit/74d7c8a7f6563a95748a009949d6ad3accd468b8) 同载时，普通与高级工业矿机预热、续燃和存入产物前，按启动者 UUID 检查高炉正上方半箱的容器权限。启动者离线后仍会检查。撤权后矿机在下一次使用箱子前停止，不取消已完成的采矿。矿石所在位置的破坏权限另行检查。旧版 Slimefun 不发送运行中的箱子检查事件。

## .37 跨领地取料与分散传送

建议配套使用 [Horizon 26.4.1 `b0d3dee3d`](https://github.com/PigeonMoe/horizon/commit/b0d3dee3d06e131a76fe464a05023f5aa4d87b13) 或包含该提交的版本，并同步更新服务端程序和动态库。SDK 接口基准仍为 `c7edf210c`。本次配套引擎修复了黏性活塞空收回时过晚检查权限、启用物品来源追踪后发射器跳过保护，以及区域线程执行跨维度分散传送时传给插件的目标世界错误。原配置和存档格式保持不变。

- 与 Slimefun dev.84 同载时，主手启动远古祭坛会检查中心的附魔权限和八个基座的容器权限。任一基座拒绝取物时，不扣除催化剂或祭品。普通附魔台、未标记的发射器和不完整的基座环不触发整环检查。这是对跨领地取料增加的同服保护。
- 盔甲锻造台会检查完好铁砧正下方的发射器。工业矿机启动时检查高炉上方的燃料箱。地狱砖栅栏只有在组成完整机器时才额外检查下方的发射器。其他插件若已禁止方块交互，点击核心不会打开菜单。
- `/spreadplayers` 逐一检查被传送玩家的起点、落点传送权限和落点移动权限。被拒的玩家留在原地，不影响其他目标。可用 `/execute in minecraft:the_nether run spreadplayers …` 检查目标世界，在主世界和下界相同坐标设置不同的移动权限，核对实际落点。

## .36 领地绕过权限

- 需要包含 [Horizon `c7edf210c`](https://github.com/PigeonMoe/horizon/commit/c7edf210c7fc79046efe4e79cc82da871761c0c5) 的 26.4.1 服务端。请先备份，更新服务端程序及同次构建的动态库，再安装插件。旧引擎缺少本版使用的权限接口。领地、玩家档案和配置格式保持不变。
- 服务器现在会在摆放实体、拴绳操作、对生物使用有害药水、损坏载具，以及自动设备放置或破坏方块时，向当前策略查询 `purtmarsarea.bypass`。自动设备按所有者的 UUID 查询，即使所有者已离线。
- 生物受伤、玩家点火、使用骨粉、踩踏耕地、触发压力板或绊线等物理机关时，按当次操作的责任人读取权限。箭矢和驯服生物使用已确认的责任人。下一次操作会重新判断，无需等待下一个游戏刻或重新登录。
- 自定义权限策略显式拒绝、查询失败或责任人不匹配时，不使用管理员等级或本地设置补授绕过权限。领地主人、成员和公共权限仍按正常规则判断。玩家互伤按双方所在领地的 PVP 设置处理。活塞和红石电流继续走自然规则。

## .35 发放领地核心

- `/pa item` 为自己或在线玩家发放核心时，先补齐相同的核心，再依次使用空格。旧档中无法识别的物品仍然占用格子。插件会跳过这些位置，保留原物品，并撤销引擎为该格自动安排的转移或掉落。
- 背包装不下时，只在玩家脚下自然掉落余量。若插入被拒绝或掉落请求未被接受，撤销本次发放中的合堆与写入。配置、领地和玩家存档格式保持不变。

## .34 存档兼容性

- 支持旧版领地文件中写成 `64.0` 的整数坐标、为空的核心编号及嵌套的 YAML 合并键。显式填写的字段优先，多份默认值按列表顺序取首个匹配项。保存时将合并结果写成普通字段，备份保留原文件。
- 同一个领地 UUID 重复出现、世界名或主人与成员的必填名称为空、坐标带小数部分或超出范围时，插件锁定保护并拒绝保存。先备份并修复原文件，再运行 `/pa reload` 和 `/pa status` 核对领地数量及成员权限。
- 读取旧的 `legacy-save/` 文件时按 Bukkit 的规则转换尺寸和编号。源文件保持原样。

## 安装与升级

1. 停服并备份原实例、插件、配置和世界。核对发布附件的 `SHA256SUMS`。旧原生版需从服务端加载清单和启用目录移除，保留其他原生插件的条目。不要同时加载两个同 ID 实现。
2. 旧服在首次启用 WASM 前，按照下节复制数据。全新实例可跳过这一步。
3. 将 `purtmarsarea.hmod` 原样放进实例的 `horizon-mods/`，在实例的 `horizon-mods.txt` 中添加或更新 `mod.purtmarsarea:true`，保留其他插件开关。将 `horizon-wasm-std.wasm` 放在 `horizon-engine` 旁边。若已有标准库，先比对校验和，不一致时使用同一工具链重新构建配套插件和标准库。
4. 按需将 `purtmarsarea.toml` 放入实例的 `panel-plugins/`。使用配套打包工具时执行 `./run-service.sh preflight`。独立安装可运行 `python3 preflight_area.py /绝对路径/实例`。脚本读取 `server.toml` 的 `engine.path`，未配置时使用配套目录布局。确认开关已启用，预检仅检查启用的插件。
5. 启动后在开放玩家进入前，确认加载清单中有 `purtmarsarea`，运行 `/pa status` 核对正常状态和实际领地数量，用无绕过权限的账号复核旧边界。插件未加载、报告锁定或数量不符时先暂停开放。回退前停服，使用备份的引擎、插件和对应世界，保留新版数据供核对。

## 迁移旧数据

使用 Python 3.11 或以上版本。将 `INSTANCE` 设为实例目录，`world` 换成实际的存档目录。发布包内的脚本可直接执行，以下命令从插件仓库根目录运行。

```sh
python3 scripts/migrate_wasm_data.py "$INSTANCE" --world world
```

工具默认从实例中的 `plugins/PurtmarsArea` 读取数据，支持 `--source` 或旧环境变量 `PURTMARSAREA_DATA_DIR`。相对路径以实例目录为基准。脚本将 `config.yml`、`areas.yml`、`areas.yml.bak`、`known-players.yml` 和 `legacy-save/*.yml` 复制到 `horizon-mod-data/purtmarsarea/`，保留原件。目标已存在时拒绝覆盖，即使目录为空也要先核对。只有备份而缺少主存档时，先确认有效快照再恢复 `areas.yml`。

传入 `--world` 时，工具将 `usercache.json` 中有匹配玩家文件的记录导出为 `verified-players.json`，同时识别 `players/data/` 和 `playerdata/`。不传时仅复制插件存档。已保存的名称和 UUID 优先。新玩家通过登录记录，添加离线成员时也可从宿主查询已有游玩记录的缓存身份。

## 构建与检查

在插件仓库根目录使用 `codex/horizon-26.4.1` 分支。将 `HORIZON` 设为 `PigeonMoe/horizon` 的 `Horizon` 分支检出路径。引擎须包含 `horizon/Cargo.toml` 的 `package.metadata.horizon.sdk` 提交。使用 `tools/ci/rust-version` 指定的 Rust，安装 `rust-src` 和 `wasm32-unknown-unknown`。默认配置和配方在 `horizon/data/purtmarsarea/`，修改后运行 `python3 scripts/generate_horizon_defaults.py`。

```sh
python3 -B -m unittest discover -s scripts
python3 -B scripts/check_horizon_sdk.py "$HORIZON" --test --locked
python3 -B scripts/check_horizon_sdk.py "$HORIZON" --wasm --locked
python3 -B scripts/package_horizon.py "$HORIZON"
export HORIZON_PURTMARSAREA_HMOD="$PWD/horizon/target/horizon-mod/purtmarsarea.hmod"
export HORIZON_WASM_STD="$PWD/horizon/target/horizon-mod/horizon-wasm-std.wasm"
export RUSTUP_TOOLCHAIN="$(cat "$HORIZON/tools/ci/rust-version")"
(cd "$HORIZON" && cargo test --locked -p horizon-mod-wasm --features runtime-fixture --test pigeon_slimefun)
```

打包会校验 `mod.wasm`、清单、源码、锁文件和嵌入资源，输出在 `horizon/target/horizon-mod/`。测试需要带有新版领地探针的引擎工作树。单独测试领地时取消设置 `HORIZON_SLIMEFUN_HMOD`。双插件测试将该变量设为匹配的 `slimefun.hmod` 绝对路径再运行最后一条命令。测试加载真实 WASM 包，采用模拟玩家和内存文件服务，不启动游戏。

## 配置与存档

插件使用 Horizon 的 `Host::data_files()` 在 `horizon-mod-data/purtmarsarea/` 中读写，单文件上限 64 MiB，另受实例配额限制。首次运行会生成缺少的 `config.yml`。运行期的数据目录由宿主管理，旧环境变量仅供迁移和预检使用。

完整核心的材质必须是固体且不受重力影响的方块，破碎掉落物可以使用任何非空气物品。修改材质后可用 `/pa reload` 热加载，同编号的旧版核心仍可放置。默认维度映射为 `world`、`world_nether`、`world_the_end`。如原存档的世界名称不同，请配置 `Settings.WorldAliases`，每项使用 Horizon 维度 ID 为键、既有存档的世界名称为值。

只指定一个维度时，其余维度保留默认映射。以下配置仅将下界映射到存档中的 `My Nether`。

```yaml
Settings:
  WorldAliases:
    'minecraft:the_nether': 'My Nether'
```

旧版若已按原始维度 ID 保存领地或配置世界规则，未指定映射的维度会沿用该 ID。若原始 ID 与默认世界名都有领地或规则，插件会锁定保护，避免擅自选择存档。请先备份并核对两个世界的领地，再为该维度明确填写存档名。要沿用原始 ID，可填写 `'minecraft:overworld': 'minecraft:overworld'`。加载时不会改名或合并存档。世界权限节点继续使用存档名，含空格的名称可加引号，例如 `'PurtmarsArea.bypass.My Nether'`。

保存失败时，插件会作废已打开的管理菜单、排队的点击和成员输入，再从磁盘回读。即使回读的领地 UUID 相同，也要重新打开菜单。回读失败后进入保护锁定，修复数据后请执行 `/pa reload`。

旧 Paper `areas.yml` 支持 schema 2/3。原始 `save/<世界名>.yml` 可放在 `legacy-save` 并执行 `/pa import`。同一存档避免两个引擎同时写入。旧玩家缓存中的名称只有同时存在相应 UUID 的玩家存档时才用于导入；其余仅含名称的记录在玩家以匹配名称进入时绑定 UUID。此后改名仍按 UUID 匹配，已知名称与 UUID 保存在 `known-players.yml`。读取失败会锁定插件已接管的保护路径，保留源文件。领地写入使用同目录原子替换，并留一份上一快照。

领地和成员存档中的权限名沿用 Paper 的大小写规则，`BUILD` 与 `build` 表示同一权限。若同一权限有多种拼写，以文件中最后出现的值为准。未知权限和非布尔值仍会阻止加载或导入。

使用 `/pa add` 或成员菜单时，优先查找同名在线玩家。离线玩家需有本服已保存的玩家记录，或同时有宿主缓存和游玩记录。查看头像和添加成员均不会绑定其他领地的旧账号。已绑定的成员头像按 UUID 匹配，旧存档的纯名称记录在本人登录或导入时本人在线才会绑定。

`Settings.PermissionNodes` 按玩家 UUID 设置 Paper 权限节点。管理和保护绕过分别默认继承 Horizon 的 OP 状态，普通玩家默认可以创建领地，未配置的按世界绕过权限按 Paper 规则继承 OP。权限节点使用小写，旧配置的混合大小写键仍可识别。同一 UUID 同时包含小写键和旧拼写时使用小写键。以下配置授予一名玩家管理权限和下界创建资格，同时继续对该玩家执行领地保护规则。

```yaml
Settings:
  PermissionNodes:
    '2da65f9c-2d65-450c-a470-873559f17905':
      PurtmarsArea.command.admin: true
      PurtmarsArea.bypass: false
      PurtmarsArea.create: true
      PurtmarsArea.bypass.world_nether: true
```

专用服可在 `server.toml` 的 `[permissions]` 中选择服务端命名权限策略。当前行为读取该策略的授权结果，`Settings.PermissionNodes` 由内置默认策略应用，也可由自定义策略显式调用。修改现有节点的 UUID 配置可用 `/pa reload` 生效。新增世界权限节点或世界别名需重启以重新收集节点。

引擎按构建玩家命令树时的管理权限过滤管理命令。补全和执行每次查询当前权限。自定义策略需要实现 `permission_handler_query_read`。只有内置策略会自动应用本地权限覆盖。步行、驾驶及船、矿车和坐骑跨越领地边界时，逐个检查玩家和嵌套乘客。局部世界事件只向当次操作借用对应玩家的权限，不把查询结果存入玩家档案。

在使用 PigeonMoe Horizon Panel 时，可将 `panel-plugins/purtmarsarea.toml` 复制到实例目录的 `panel-plugins/`。页面在运行时确认插件已加载后提供领地状态、运行配置、拦截计数、最近爆炸记录和重载。重载会重新读取配置与存档，请先备份并核实当前实例。

## 创建与扩建

在原版工作台用 8 个箱子围住 1 个普通玻璃，合成 **初始领地核心**。放置后保护 4×4×4 格。右击核心，进入「扩建领地」即可查看六个方向的可扩建尺寸。扩建会消耗背包中的 1 个生活技能「领地升级套装」，选定的一面向外增加最多 4 格。

`Settings.MaxExpansionSideLength` 为 X/Z 共用的边长上限，默认为 64。Y 轴扩建可到达当下维度的建筑高度上下界。与现有领地重叠、超出世界边界或无法保存时，扩建失败并保留套装。旧核心和已经保存的边界按原尺寸保留。

领地主人和管理员可在主手持生活技能「扩建标尺」右击领地核心，或在获准管理的领地内右击空气，打开「扩建预览」。预览列出六个方向的可扩建尺寸、坐标和限制。点击可行方向可临时看到仅自己可见的边界粒子。预览无需消耗物品。

## 领地传送

运行 `/purtmarsarea travel`、`/pa travel` 或 `/area travel`，从当前维度的领地列表选择目的地。列表包含自己的领地，以及你可进入和传送的受信任领地。服务端检查出发位置的传送权限，并在目标领地主核心附近寻找安全落点。每次成功传送消耗背包中的 1 个生活技能「领地传送符」。失败时保留传送符。

## 插件间领地事件

引擎通过 `player_position_committed` 确认玩家移动或传送成功后，插件使用 `notify_mod_events` 向订阅 `mod_event` 的服务端插件同步投递领地事件。从一块领地直接进入另一块时，同一批次先发送 `purtmarsarea:area_leave`，再发送 `purtmarsarea:area_enter`。延迟通知队列已满时，这两个事件仍会同步送达。同一领地内移动、两端均在荒地和被拒绝的移动或传送均无事件。

每条事件的 JSON 上限为 64 KiB。若任一领地快照序列化失败、超限或未通过宿主校验，整批事件均不发送，服务端日志会报告原因。已完成的移动或传送不受影响。

事件负载是 UTF-8 JSON。顶层 `schema` 当前为 `1`，`player` 包含 UUID 字符串 `uuid` 和账号名 `name`。`area` 包含领地 UUID `id`、存档世界名 `world`、主人 UUID `owner_uuid`（旧存档尚未绑定时为 `null`）、`owner_name`、`name`、`welcome`、`farewell`、权限 `flags`、成员 `members` 和保护区块列表 `volumes`。每个保护区块按 XYZ 顺序使用 `core_pos`、`min`、`max`，边界含端点，`core` 是配置中的核心类型。

## 功能范围

点击铜箱时会先检查容器权限，覆盖四个氧化阶段和对应的涂蜡状态。手持领地核心放置时，点击的方块和准备放置的位置都需要建造权限。

| 功能 | 当前实现 |
| --- | --- |
| 领地 | 工作台合成初始核心、旧核心兼容、指定方向扩建、三维边界、重叠检查、主人 UUID、成员独立权限、拆除与破碎核心 |
| 游戏界面 | 核心右键首页，领地与成员分页，成员独立设置及恢复默认，通过私密聊天输入成员名，Shift 点击移除。穿越边界和创建成功时显示领地标题，开启 `particle` 的领地显示边界 |
| 命令 | `/purtmarsarea`、`/pa`、`/area`。支持信息、列表、菜单、命名、成员管理、权限开关、发放、保存、重载、导入、管理诊断 |
| 玩家保护 | 方块放置和拆除、水桶、双箱、门、龙蛋左右键、实体交互、地面及乘骑移动、主动丢弃、物品与箭矢拾取。使用拴绳或剪刀批量操作时逐个检查生物及船只。`/tp`、`/spreadplayers`、末影珍珠、紫颂果、观察者与原版门户传送检查原点和落点。喷溅和滞留药水逐目标检查有害效果。实体伤害按负责玩家和受击实体检查相应权限。载具受伤另外检查自然保护或攻击者的建造权限 |
| 世界保护 | 火与流体、活塞、自然生物生成、海绵逐方块吸水、漏斗和漏斗矿车的传输与吸入、发射器和投掷器、爆炸、下落方块。压力板、绊线、木按钮和大垂滴叶的踩踏按触发实体检查，红石电平另行检查。末影人、兔子、蠹虫、船及弹射物改变方块前检查建造权限，包括紫颂花、饰纹陶罐、滴水石和叶片倾斜。树木、巨型蘑菇、骨粉造成的次级变更，以及草地、藤蔓、竹子、幽匿和滴水石等扩散逐目标检查。核心还检查邻居通知和形状更新。Slimefun 工位同时检查输入发射器，包括洗矿机和压力机的上层发射器 |
| 载具回退 | 其他插件可更改回退的坐标、朝向及目的世界。跨世界时逐个检查载具及乘客的权限，保留获准乘客的座位。载具回退被拒后卸下直接乘客，并单独检查首位被拒乘客能否返回。客户端驱动船只或坐骑时，达到 Paper 的距离或视角变化阈值即检查驾驶员的跨格移动权限。船只随后在服务端 tick 检查乘客 |

Rust 测试覆盖边界与重叠、权限与玩家改名、旧存档迁移、存储失败后的保护、爆炸预判、粒子采样、下落方块来源、伤害责任、生长筛选和压力机结构。历史记录中，旧引擎使用 26.3 方块资源验证生长与施肥的逐方块拦截、坐骑库存位置、漏斗矿车移动子步的端点和物品保留、被拒绝入境时矿车停回原位并保留座位、压力板与叶片的实体触发、船撞睡莲及弹射物命中的掉落。Horizon.12 曾与 PigeonAuth、Slimefun 在同一服务端进行 26.3 客户端联测，领地部分记录了 22 个用例，新加入的插件间领地事件需随新引擎提交联测。
