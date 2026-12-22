# PigeonMoe Horizon 26.4.1 交付资料

这套资料对应 macOS Apple Silicon 候选版，主包只启用 Slimefun。PurtmarsArea 可单独安装。示例和旧服兼容补丁均未装入主包。

| 目标 | 入口 |
| --- | --- |
| 开发独立服务端插件 | [开发说明](源码/独立服务端插件.md) · [WelcomeExample](源码/WelcomeExample/README.md) · [原生 SDK 解包和构建](开发包/README.md) |
| 安装或更新 | [交接说明](交接说明.md) · [服务端](部署/服务端.md) · [Slimefun](部署/Slimefun.md) · [PurtmarsArea](部署/PurtmarsArea.md) |
| 核对旧服插件 | [生活技能补丁与模拟玩家测试](验证/旧服插件/说明.md) · [兼容性报告](验证/旧服插件/report.json) |
| 复查交付结果 | [后台验收步骤](验证/说明.md) · [分组记录](验证/tests.json) · [Air 部署记录](Air-部署记录.md) |

## 对应源码

[构建记录](源码/revisions.json)保存了打包时的确切提交。后续补交资料不改变插件版本或服务端 SDK 标识。请按下表检出配套源码，尤其不要用当前 Slimefun 的提交号代替 Horizon 的 SDK 标识。

| 项目 | 构建提交 |
| --- | --- |
| Horizon | [`915252627`](https://github.com/PigeonMoe/horizon/tree/91525262771ecc3080507ea7a64e43140c028d69) |
| Slimefun | [`319ce1b0d`](https://github.com/PigeonMoe/Slimefun/tree/319ce1b0d4b0721b171585243a4eebf0a757f4ae) |
| PurtmarsArea | [`843b6b70a`](https://github.com/PigeonMoe/PurtmarsArea/tree/843b6b70adb9e882eca2eb37570125058fd1c46b) |
| PigeonAuth | [`24817987b`](https://github.com/PigeonMoe/PigeonAuth/tree/24817987be5857a6d3bb92a15283224b7a9965e9) |

同版引擎文档包括[打包流程](https://github.com/PigeonMoe/horizon/blob/91525262771ecc3080507ea7a64e43140c028d69/docs/pigeonmoe-26.4.1.md)、[服务端](https://github.com/PigeonMoe/horizon/blob/91525262771ecc3080507ea7a64e43140c028d69/docs/server.md)、[托管](https://github.com/PigeonMoe/horizon/blob/91525262771ecc3080507ea7a64e43140c028d69/docs/hosting.md)和 [PigeonAuth 与面板 HTTPS](https://github.com/PigeonMoe/horizon/blob/91525262771ecc3080507ea7a64e43140c028d69/docs/pigeonauth.md)。

本目录保存源码、脚本与验收记录。交接说明提及的运行包、SDK 分卷、Git 增量包和源码压缩包均为单独交付文件。无需这些压缩包即可运行示例单元测试。核对原始交付包时，需要本地保留的对应文件。

Air 记录描述交付时的检查结果。后台测试未启动游戏客户端或专用游戏引擎，未验证真实玩家加入、世界升级或公网 HTTPS。
