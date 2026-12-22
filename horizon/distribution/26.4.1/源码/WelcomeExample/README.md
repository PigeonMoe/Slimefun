# 第一个 Horizon 服务端 WASM 插件

这是交付包外的源码示例。游戏主包只启用 Slimefun，示例不会自动安装。源码基于 PigeonMoe Horizon 26.4.1 的 `91525262771ecc3080507ea7a64e43140c028d69`。

插件用 `player_logged_in` 接收玩家进入服务器的事件，向该玩家的快捷栏显示一条提示。它不添加方块、物品、命令或持久化数据。两个单元测试分别检查提示只发给刚进入的玩家，以及玩家提前离开时不会发给别人。

## 从源码构建

准备与该提交一致的 Horizon 工作树、Git、Rust 1.99.1、`rust-src` 和 `wasm32-unknown-unknown` 目标。此示例使用本地工作树中的 Mod API。若需要从增量包恢复工作树，请参考上级交接说明的基线版本。

如果已有正确版本和组件，可以跳过工具链安装行。部分 macOS 主机的 Homebrew 工具链排在 rustup 之前，示例脚本会在当前进程内选择目标版本。

```sh
rustup toolchain install 1.99.1 --profile minimal --component rust-src --target wasm32-unknown-unknown
export RUSTUP_TOOLCHAIN=1.99.1
./build.sh /path/to/horizon test
./build.sh /path/to/horizon build
```

`build` 会测试源代码，构建当前工作树的打包工具、编译 WASM 并校验包，生成 `target/horizon-mod/welcome_example.hmod`。打包工具在 Horizon 工作树内的临时目录中构建，退出后删除该目录。修改 Cargo 依赖后先运行 `./build.sh /path/to/horizon lock` 更新锁文件，再提交锁文件。

## 变成自己的插件

- 修改 `horizon-mod.toml` 的 ID、名称和版本，保留 `side = "server"`，保留这个版本打包器要求的 `capabilities = ["registries"]`，再按需要申请其他能力。
- 在 `Cargo.toml` 更新项目名和版本，在 `src/lib.rs` 添加逻辑和测试。升级 SDK 时将 `sdk` 改为对应的完整提交，重新验证接口。脚本会按清单的 ID 命名输出文件。
- 在隔离实例中验证。复制编译的包到 `instance/horizon-mods/`，合并 `instance/horizon-mods.txt` 的 `mod.welcome_example:true`，保留原有插件配置。使用与引擎匹配的共享标准库，重启实例后加载。此示例使用原有的游戏提示，客户端无需另装插件。

更完整的业务插件可以参考随附的 Slimefun 源码。已有 Bukkit、Spigot 或 Paper 插件需要重写其与游戏交互的部分。
