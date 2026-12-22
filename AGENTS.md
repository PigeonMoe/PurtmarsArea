# PurtmarsArea 开发与发布

在 `codex/horizon-26.4.1` 分支开发和发布，提交信息使用中文。目标为 PigeonMoe Horizon 26.4.1 服务端 WASM 插件，使用 `PigeonMoe/horizon` 的 `Horizon` 分支。SDK 基准见 `horizon/Cargo.toml` 中的 `package.metadata.horizon.sdk`，构建步骤见 [Horizon 说明](horizon/README.md)。

- 通过 `Host::data_files()` 访问实例的 `horizon-mod-data/purtmarsarea/`。保留配置、旧领地格式、权限、玩家记录和备份兼容性。首次从原生版升级前停服迁移数据，避免与同 ID 的原生插件同时加载。
- 修改默认配置或配方后运行 `python3 scripts/generate_horizon_defaults.py`。运行 Rust 测试、WASM 目标检查、离线迁移测试和实际包加载测试，分别验证独立加载和与 Slimefun 共用标准库。未经用户明确要求不启动 Minecraft 服务端。分开记录模拟宿主验证、真实服务端验证与真人玩家验收。
- 验证后提交并推送到 origin。GitHub Release 使用对应提交和版本标签，主包为 `purtmarsarea.hmod`，附同次构建的 `horizon-wasm-std.wasm`、面板条目 `purtmarsarea.toml`、迁移工具 `migrate_wasm_data.py`、`verification.json` 与 `SHA256SUMS`。说明安装、启用和数据迁移方法。先核验所有附件与本地一致，再标记为 Latest。按用户指定的范围处理旧发布和标签。
- 保留 Paper 26.2 / Java 25+ / TabooLib 版本 `2.1.1+26.2` 的原始 `PurtmarsArea.jar` 和原交付记录。该 JAR 仅用于 Paper，SHA-256 为 `dd15a504cb2e34849960f0b53d78a349ab4e23adfb9276951932bea47f969eb5`。
