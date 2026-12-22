# Air 部署记录

复核时间为 2026-12-22T01:09:53+08:00。提交 `91525262771ecc3080507ea7a64e43140c028d69`。新版已经放入独立目录，主服与测试服继续运行 26.3。未配置新版自启，未接受 EULA，未导入或升级玩家世界。

## 逐项复核

- 三份压缩包和主包校验清单与本机的 SHA-256 一致。Air 上复核主包 494 个文件和 14 个 Apple Silicon 程序或动态库的本地签名。详细结果见 [Air.json](验证/Air.json)。
- 部署前后的 4 项服务状态与进程号、6 个监听端口对应的进程均相同。核对两个实例的运行脚本、配置、模组开关和已有 WASM 安装包，共 12 个文件，摘要相同。两个管理接口对匿名请求均返回 401。未用实时存档内容作比较。
- 新版只启用 Slimefun。单独更新、禁用、缺失标准库、校验失败、恢复与叠加可选领地插件分别通过隔离验证。领地包未装入候选实例。生产服若有领地保护，切换前务必先在副本验证权限。
- Air 上的 15 项配置预检、PigeonAuth 临时 SQLite 账号和重启、回环 HTTPS 证书与会话均已测试。旧服配置中的认证字段可以识别，预检拒绝用 26.3 的资源启动 26.4.1。未读取旧库玩家记录，没有将账号库或密钥复制到新实例。混合登录与公网 HTTPS 都未启用。
- 未启动游戏进程。旧插件兼容性只在临时目录中测试 WASM 加载和初始化，没有复制实际地图、权限或配置。

| 来源 | 测试组合 | 结果 |
| --- | --- | --- |
| 主服 | 生活技能、建筑与新版 Slimefun | 被加载器拒绝，`WASM refused lifeskills runtime`，`WASM refused pigeon_structures runtime` |
| 主服 | `lifeskills` 与新版 Slimefun | 被加载器拒绝，`WASM refused lifeskills runtime` |
| 主服 | `pigeon_structures` 与新版 Slimefun | 被加载器拒绝，`WASM refused pigeon_structures runtime` |
| 测试服 | 生活技能、建筑与新版 Slimefun | 被加载器拒绝，`WASM refused lifeskills runtime`，`WASM refused pigeon_structures runtime` |
| 测试服 | `lifeskills` 与新版 Slimefun | 被加载器拒绝，`WASM refused lifeskills runtime` |
| 测试服 | `pigeon_structures` 与新版 Slimefun | 被加载器拒绝，`WASM refused pigeon_structures runtime` |

### 旧插件可以怎样迁移

上表记录原包的结果。主服和测试服的旧包都需要新标准库和同版 SDK。探索建筑的源码和数据可保持原样重新编译。生活技能需补齐表格、调整标题调用，并在工坊不可用时改用已有的分页配方界面。若要完全保留旧商人界面，还需要额外适配。

新编译的两个临时插件分别与 Slimefun 配对、再同时载入，在开发机和 Air 上的三种组合都完成初始化。生活技能的 40 项原有测试与 2 项模拟玩家菜单测试通过。这些验证仅用于评估迁移工作量。两端临时插件都不属于交付实例，主包只启用 Slimefun。见[复编记录和补丁](验证/旧服插件/说明.md)。

## 准备游戏文件

检查时两台机器都缺少 26.4.1 资源，SSH 下的启动器无法使用用户钥匙串。若资源尚未导入，请在 Air 已解锁的本机终端执行以下命令。需要已登录并拥有 Java 版的账号。资源脚本只准备和检查文件，不启动游戏。若已准备过资源，可直接执行最后两项检查。

```sh
cd "$HOME/Library/Application Support/PigeonMoe Horizon/candidates/Horizon-26.4.1-915252627/server" && \
  /usr/bin/python3 -B prepare-resources.py --launcher && \
  /usr/bin/python3 -B prepare-resources.py --check && \
  ./run-service.sh preflight
```

预检通过后仍需单独安排账号、世界与受保护区域的副本验证。外网面板还需要实际域名、TLS 证书、同机反向代理和单独的访问密钥。详情见[交接说明](交接说明.md)。
