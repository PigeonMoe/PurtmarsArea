# PurtmarsArea for Horizon

本目录是 PigeonMoe Horizon 26.4.1 的服务端原生插件候选版 `2.1.1-horizon.31`。当前仅做后台构建和测试。保留原有 Paper 26.2 的 `PurtmarsArea.jar` 发行文件，版本为 `2.1.1+26.2`。

## 后台构建与检查

从插件仓库根目录操作。使用 `horizon/horizon-mod.toml` 中 `[native].horizon` 指定的引擎提交，将 `HORIZON` 设置为引擎源码绝对路径。Rust 版本见引擎的 `tools/ci/rust-version`。需要 Python 3.11 或更新版本。

```sh
python3 scripts/check_horizon_sdk.py "$HORIZON" --test --locked
python3 scripts/package_horizon.py "$HORIZON"
```

第二条命令使用 `cargo-horizon-mod build --package-only` 打出 `horizon/target/horizon-mod/purtmarsarea.hmod`，校验清单、文件列表、源码内容和 SHA-256。这个包包含原生插件源码。部署时由匹配引擎的构建工具为目标系统和 CPU 架构编译原生库。无需给玩家分发插件。

原生编译阶段只提供源码。默认配置和领地核心配方保存在 `horizon/data/purtmarsarea/`，修改后从仓库根目录执行 `python3 scripts/generate_horizon_defaults.py` 同步到 `horizon/src/defaults.rs`。打包前会核对两份内容，现有服务器的 `plugins/PurtmarsArea/config.yml` 保持不变。

如需在本机检查原生编译，指定一个新的 SDK 输出目录。已有同提交、同平台的专用服务端 SDK 时可直接执行第二条命令。

```sh
(cd "$HORIZON" && python3 tools/prebuilt_game.py build "$SDK_DIR" --server)
python3 scripts/package_horizon.py "$HORIZON" --server-sdk "$SDK_DIR"
```

`--server-sdk` 同时生成 `horizon/target/horizon-mod/native/<引擎提交前12位>/server/` 下的本机动态库。正式导出还需要同版本的引擎运行库、原生插件清单和合法取得的游戏资源。更换引擎提交要同步更新插件锁定值并重新编译。

## 单独导出服务端

先准备可运行的 `horizon-launcher`、Rustup、Python 3.11 或更新版本、JDK 25、兼容的 Minecraft Java Edition 26.4.1 客户端安装和对应的 26.4.1 服务端 JAR。使用绝对路径设置 `MINECRAFT_DIR` 及 `SERVER_JAR`。

```sh
cd "$HORIZON"
export RUSTUP_TOOLCHAIN="$(cat tools/ci/rust-version)"  # 1.99.1
rustup toolchain install "$RUSTUP_TOOLCHAIN"
rustup component add rust-src --toolchain "$RUSTUP_TOOLCHAIN"
rustup target add wasm32-unknown-unknown --toolchain "$RUSTUP_TOOLCHAIN"

cargo build --release --locked -p horizon-game --bin horizon-client --no-default-features
cargo build --release --locked -p horizon-ctl --bin horizon-ctl
cargo build --release --locked -p horizon-prepare -p horizon-server
cargo run --release --locked -p cargo-horizon-mod -- wasm-std "$PWD/target/release/horizon-wasm-std.wasm"
```

从已拥有的游戏安装导入资源。编译导出器后，将命令输出目录中的 `server/`、`client/` 和 `manifest.json` 复制到当前源码根目录的 `exporters/`。

```sh
target/release/horizon-prepare --prepare --root "$PWD" --minecraft-dir "$MINECRAFT_DIR" --server-jar "$SERVER_JAR"
target/release/horizon-prepare compile-exporters --root "$PWD"
```

安装开发版并把命令返回的完整 `developer-…` 标识赋给 `DEVELOPER_TAG`。将 SDK 输出路径设为新的绝对目录。

```sh
horizon-launcher developer-install "$PWD" --program "$PWD/target/release/horizon-client" --trust-unsigned
horizon-launcher prepare --version "$DEVELOPER_TAG" --minecraft "$MINECRAFT_DIR"
python3 tools/prebuilt_game.py build "$SDK_DIR" --server
```

将 `purtmarsarea.hmod` 解包到新的目录 `MOD_DIR`，确保该目录直接包含 `horizon-mod.toml` 和 `Cargo.toml`。选择尚不存在的绝对路径 `EXPORT_DIR`。启动器使用与开发版相同的提交、主机架构和 Rust 版本校验本地 SDK，然后导出已链接原生插件的专用引擎。

```sh
mkdir "$MOD_DIR"
unzip /path/to/purtmarsarea.hmod -d "$MOD_DIR"
HORIZON_LAUNCHER_DEVELOPER_SDK="$SDK_DIR" horizon-launcher native-build "$MOD_DIR" \
  --version "$DEVELOPER_TAG" --server-output "$EXPORT_DIR" --trust-native-code
target/release/horizon-server --dir "$SERVER_DIR" config set "engine.path=$EXPORT_DIR/horizon-engine"
```

如果服务目录已经显式设置 `engine.resources`，请确认它仍指向兼容的 26.4.1 资源。新导出目录的资源位于 `$EXPORT_DIR/.local/horizon-client/26.4.1`。

随后按服务端维护流程重启进程。通过受访问密钥保护的 `GET /api/v1/mods` 核对加载的 `purtmarsarea` ID。开发版的提交要求严格匹配。

构建流程见匹配引擎仓库中的 `docs/modding/src/how-to/native-mods/07-local-developer-builds.md` 和 `docs/modding/src/how-to/native-mods/12-standalone-server-export.md`。

### 预检候选 Horizon 版本

在插件仓库根目录执行以下命令。第一条用候选引擎源码执行 `cargo check --tests`，第二条用当前锁定版本的引擎源码执行单元测试。

```sh
python3 scripts/check_horizon_sdk.py /absolute/path/to/candidate-horizon
python3 scripts/check_horizon_sdk.py /absolute/path/to/pinned-horizon --test --locked
```

预检仅在临时副本里切换 API 路径，允许 Cargo 更新副本中的依赖锁。传入 `--locked` 可禁止变更依赖。脚本保留 Cargo 的退出码，汇总编译器报告的缺失事件，且不会启动游戏或替换发布包。编译通过后，仍需核对服务端的事件派发和领地保护行为，再更新正式版本锁定值。

## 配置与存档

启动时从服务目录的 `plugins/PurtmarsArea` 读取 `config.yml` 和 `areas.yml`，也可以用环境变量 `PURTMARSAREA_DATA_DIR` 指定目录。缺少 `config.yml` 时从包内的默认配置生成文件。完整核心的材质必须是固体且不受重力影响的方块，破碎掉落物可以使用任何非空气物品。修改材质后可用 `/pa reload` 热加载，同编号的旧版核心仍可放置。默认维度映射为 `world`、`world_nether`、`world_the_end`。如原存档的世界名称不同，请配置 `Settings.WorldAliases`，每项使用 Horizon 维度 ID 为键、既有存档的世界名称为值。

旧 Paper `areas.yml` 支持 schema 2/3。原始 `save/<世界名>.yml` 可放在 `legacy-save` 并执行 `/pa import`。同一存档避免两个引擎同时写入。旧玩家缓存中的名称只有同时存在相应 UUID 的玩家存档时才用于导入；其余仅含名称的记录在玩家以匹配名称进入时绑定 UUID。此后改名仍按 UUID 匹配，已知名称与 UUID 保存在 `known-players.yml`。读取失败会锁定插件已接管的保护路径，保留源文件。领地写入使用同目录原子替换，并留一份上一快照。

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

引擎按构建该玩家命令树时的管理权限过滤管理命令。补全和执行每次查询当前权限。持有服务端宿主的在线玩家保护、核心创建和管理菜单使用所选策略。步行和驾驶时按当前玩家的 `purtmarsarea.bypass` 权限判断。船、矿车和坐骑跨越领地边界时，按同一策略逐个检查乘客，包含嵌套乘客。耕地践踏、物理红石、活塞以及仅提供基础宿主的保护回调继续使用已有的事件身份与配置。

在使用 PigeonMoe Horizon Panel 时，可将 `panel-plugins/purtmarsarea.toml` 复制到服务目录的 `panel-plugins/`。页面在运行时确认插件已加载后提供状态、拦截计数和最近爆炸记录。

## 创建与扩建

在原版工作台用 8 个箱子围住 1 个普通玻璃，合成 **初始领地核心**。放置后保护 4×4×4 格。右击核心，进入「扩建领地」即可查看六个方向的可扩建尺寸。扩建会消耗背包中的 1 个生活技能「领地升级套装」，选定的一面向外增加最多 4 格。

`Settings.MaxExpansionSideLength` 为 X/Z 共用的边长上限，默认为 64。Y 轴扩建可到达当下维度的建筑高度上下界。与现有领地重叠、超出世界边界或无法保存时，扩建失败并保留套装。旧核心和已经保存的边界按原尺寸保留。

领地主人和管理员可在主手持生活技能「扩建标尺」右击领地核心，或在获准管理的领地内右击空气，打开「扩建预览」。预览列出六个方向的可扩建尺寸、坐标和限制。点击可行方向可临时看到仅自己可见的边界粒子。预览无需消耗物品。

## 领地传送

运行 `/purtmarsarea travel`、`/pa travel` 或 `/area travel`，从当前维度的领地列表选择目的地。列表包含自己的领地，以及你可进入和传送的受信任领地。服务端检查出发位置的传送权限，并在目标领地主核心附近寻找安全落点。每次成功传送消耗背包中的 1 个生活技能「领地传送符」。失败时保留传送符。

## 插件间领地事件

引擎通过 `player_position_committed` 确认玩家移动或传送成功后，插件使用 `notify_mod_events` 向订阅 `mod_event` 的服务端插件同步投递领地事件。从一块领地直接进入另一块时，同一批次先发送 `purtmarsarea:area_leave`，再发送 `purtmarsarea:area_enter`。延迟通知队列已满时，这两个事件仍会同步送达。同一领地内移动、两端均在荒地和被拒绝的移动或传送均无事件。

SDK 和引擎均须使用清单 `[native]` 中锁定的 Horizon 提交。每条事件的 JSON 上限为 64 KiB。若任一领地快照序列化失败、超限或未通过宿主校验，整批事件均不发送，服务端日志会报告原因。已完成的移动或传送不受影响。

事件负载是 UTF-8 JSON。顶层 `schema` 当前为 `1`，`player` 包含 UUID 字符串 `uuid` 和账号名 `name`。`area` 包含领地 UUID `id`、存档世界名 `world`、主人 UUID `owner_uuid`（旧存档尚未绑定时为 `null`）、`owner_name`、`name`、`welcome`、`farewell`、权限 `flags`、成员 `members` 和保护区块列表 `volumes`。每个保护区块按 XYZ 顺序使用 `core_pos`、`min`、`max`，边界含端点，`core` 是配置中的核心类型。

## 功能范围

点击铜箱时会先检查容器权限，覆盖四个氧化阶段和对应的涂蜡状态。手持领地核心放置时，点击的方块和准备放置的位置都需要建造权限。

| 功能 | 当前实现 |
| --- | --- |
| 领地 | 工作台合成初始核心、旧核心兼容、指定方向扩建、三维边界、重叠检查、主人 UUID、成员独立权限、拆除与破碎核心 |
| 游戏界面 | 核心右键首页，领地与成员分页，成员独立设置及恢复默认，通过私密聊天输入成员名，Shift 点击移除。穿越边界和创建成功时显示领地标题，开启 `particle` 的领地显示边界 |
| 命令 | `/purtmarsarea`、`/pa`、`/area`。支持信息、列表、菜单、命名、成员管理、权限开关、发放、保存、重载、导入、管理诊断 |
| 玩家保护 | 方块放置和拆除、水桶、双箱、门、龙蛋左右键、实体交互、地面及乘骑移动、主动丢弃、物品与箭矢拾取。使用拴绳或剪刀批量操作时逐个检查生物及船只。`/tp`、末影珍珠、紫颂果、观察者与原版门户传送检查原点和落点。喷溅和滞留药水逐目标检查有害效果。实体伤害按负责玩家和受击实体检查相应权限。载具受伤另外检查自然保护或攻击者的建造权限 |
| 世界保护 | 火与流体、活塞、自然生物生成、海绵逐方块吸水、漏斗和漏斗矿车的传输与吸入、发射器和投掷器、爆炸、下落方块。压力板、绊线、木按钮和大垂滴叶的踩踏按触发实体检查，红石电平另行检查。末影人、兔子、蠹虫、船及弹射物改变方块前检查建造权限，包括紫颂花、饰纹陶罐、滴水石和叶片倾斜。树木、巨型蘑菇、骨粉造成的次级变更，以及草地、藤蔓、竹子、幽匿和滴水石等扩散逐目标检查。核心还检查邻居通知和形状更新。Slimefun 工位同时检查输入发射器，包括洗矿机和压力机的上层发射器 |
| 载具回退 | 其他插件可更改回退的坐标、朝向及目的世界。跨世界时逐个检查载具及乘客的权限，保留获准乘客的座位。载具回退被拒后卸下直接乘客，并单独检查首位被拒乘客能否返回。客户端驱动船只或坐骑时，达到 Paper 的距离或视角变化阈值即检查驾驶员的跨格移动权限。船只随后在服务端 tick 检查乘客 |

Rust 测试覆盖边界与重叠、权限与玩家改名、旧存档迁移、存储失败后的保护、爆炸预判、粒子采样、下落方块来源、伤害责任、生长筛选和压力机结构。历史记录中，旧引擎使用 26.3 方块资源验证生长与施肥的逐方块拦截、坐骑库存位置、漏斗矿车移动子步的端点和物品保留、被拒绝入境时矿车停回原位并保留座位、压力板与叶片的实体触发、船撞睡莲及弹射物命中的掉落。Horizon.12 曾与 PigeonAuth、Slimefun 在同一服务端进行 26.3 客户端联测，领地部分记录了 22 个用例，新加入的插件间领地事件需随新引擎提交联测。
