# Slimefun 0.1.0-dev.33

适用于 PigeonMoe Horizon 26.4.1，服务端专用。插件编译基线为 `91525262771ecc3080507ea7a64e43140c028d69`。本包仅包含 Slimefun、匹配的 WASM 标准库、示例开关和面板配置。不要复制到 26.3 现网。

## 单独更新 Slimefun

1. 先确认服务端与 26.4.1 候选版的接口和 WASM 标准库兼容。备份现有插件、标准库、开关与世界，安排维护窗口。
2. 停服后将 `slimefun.hmod` 放到实例的 `horizon-mods/`。合并 `horizon-mods.txt` 中的 `mod.slimefun:true`，保留其他开关。实例的 `panel-plugins/slimefun.toml` 提供状态命令。
3. 引擎旁的 `horizon-wasm-std.wasm` 必须匹配。如果还有其他 WASM 插件，替换共享标准库前先验证它们。重启实例后核对 `/sf status`、`/sf guide`、研究、背包与机器数据。
4. 只更换兼容的插件时可复用引擎。没有在线热卸载承诺。原生库则需匹配引擎构建、目标平台和编译工具链。

本版保留旧存档的离线文件读取。文档中涉及旧服备份导出的段落仅供历史数据转换使用，无须配置数据库或启用同步服务。

本次使用后台程序、隔离文件与回环网络进行验证。没有启动 Minecraft 客户端或专用游戏引擎，未校验实际玩家登录、世界升级、生产证书或公网入口。运行包未发布到 GitHub Releases。
