# Horizon 26.4.1 原生服务端 SDK

针对 Apple Silicon macOS 和 Rust 1.99.1。精确提交为 `91525262771ecc3080507ea7a64e43140c028d69`。通用服务器功能优先使用 WASM，参见 [WelcomeExample](../源码/WelcomeExample/README.md)。只有原生插件或调用原生 SDK 工具时才需要此开发包。

## 提取 SDK

[unpack.sh](unpack.sh) 供查阅解压流程。仓库不包含 SDK 分卷，实际解压请使用包内自带的脚本，以通过原包摘要校验。先在 [验证记录](验证.json) 中核对 `zip` 文件名和 `sha256`，再解压整个开发包，进入有 `unpack.sh` 的目录执行下列命令。脚本先核对文件摘要，再用系统自带的 tar 解开 Horizon 生成的 runtime、api、engine 三个分卷。最后核对全部 688 个 SDK 文件。已有 `server-sdk` 时脚本会停止，保留目录原样。不要在同一目录并行运行多个解压任务。

```sh
/bin/sh ./unpack.sh
export HORIZON_PREBUILT_SDK="$PWD/server-sdk"
```

`surface.json` 与 `calls.json` 由同一提交的 Horizon 工具导出，可用于查阅接口。工具报告了 136 条未分类提示，涉及条件编译、宏展开与手写序列化等，详见 `surface-notes.txt`。接口清单有遗漏时，以该提交的源代码、编译和实际加载结果为准。另附 `build-data.tar.xz`，其中的构建信息已经包含在上述三卷内，无需重复解压。此包通过本地文件路径使用，没有发布到公共 SDK 索引。

## 复现原生领地插件构建

准备好 Rust、对应版本的 Horizon 源码、Python 3.11 或以上和 macOS 命令行工具。检出 [PurtmarsArea 的配套提交](https://github.com/PigeonMoe/PurtmarsArea/tree/843b6b70adb9e882eca2eb37570125058fd1c46b) 或解压交付目录中的 `源码/PurtmarsArea-843b6b70a-src.zip`，将下列示例路径改成实际目录。使用完全相同的提交，以免载入不匹配的原生库。

```sh
export RUSTUP_TOOLCHAIN=1.99.1
export PATH="$(rustup run 1.99.1 rustc --print sysroot)/bin:$PATH"
export HORIZON_CHECKOUT="/path/to/horizon"
cd "/path/to/PurtmarsArea"
python3 -B scripts/package_horizon.py "$HORIZON_CHECKOUT" --server-sdk "$HORIZON_PREBUILT_SDK"
```

命令会编译同一工作树内的插件打包工具，并以此 SDK 链接原生领地插件。输出在 `horizon/target/horizon-mod/native/91525262771e/server/`。原生模块需要和其他原生模块一起维护加载清单。部署细节见[领地包说明](../部署/PurtmarsArea.md)。

仅使用自己信任的原生插件与构建工具。开发包单独存放。服务端主包已含运行所需的文件，实例的 `horizon-mods` 只需对应的插件包。跨架构、改动引擎或切换 Rust 版本后重新配套验证。
