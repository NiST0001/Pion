# Oneiron 桌面装配

## 通过工作流构建 Windows、macOS 和 Linux

在 GitHub Actions 手动运行 [Desktop installers](../../.github/workflows/desktop-installers.yml)，勾选 `authorize_ci_dependencies`。选择已包含本次源码的分支。每个目标分别构建、装配并通过 `--probe-only` 检查诊断管道，产物从该次运行的 Artifacts 下载：

| 目标 | Artifact | 内容 |
| --- | --- | --- |
| Windows x64 | `Oneiron-unsigned-x86_64-pc-windows-msvc` | Inno Setup EXE，首次安装默认基础版，勾选「创作工作台」装创作版 |
| macOS Apple Silicon | `Oneiron-<edition>-aarch64-apple-darwin` | 未签名 DMG |
| macOS Intel | `Oneiron-<edition>-x86_64-apple-darwin` | 未签名 DMG |
| Linux x64 | `Oneiron-<edition>-x86_64-unknown-linux-gnu` | Wayland 应用 tar.gz，解压后执行 `./Oneiron/oneiron` |

`edition` 为 `lite`（基础）、`creation`（创作）、`agent`（智能体）或 `full`（创作和智能体）。每种架构只编译两次，先装配 Lite 和 Creation，再分别加入完整智能体依赖得到 Agent 和 Full。macOS 装配命令分别追加 `--edition lite --installer` 或 `--edition creation --installer`，每次使用独立输出目录，保留现有单版本装配入口。

Windows 本地制作双版本安装包时，先用 `npm run build -- --without-creation` 构建，运行 `node scripts/desktop-package/package.mjs --runtime out/desktop-runtime --output out/lite --edition lite` 暂存基础版，再用 `npm run build -- --with-creation` 构建创作版，运行 `node scripts/desktop-package/package.mjs --runtime out/desktop-runtime --output out/desktop --lite out/lite/oneiron --installer`。两次使用同一源码与目标架构。省略 `--lite` 时只装配当前构建。

Linux 在 Ubuntu 24.04 上编译 node-pty，复用临时用户目录内的本机安装，再从解压目录核对启动和 PTY 加载。桌面菜单和本机绝对路径启动器留在临时目录。macOS 使用 GitHub 托管的 Mac 构建，无需提供 Apple 账号。Developer ID 签名与公证另见[签名说明](../desktop-sign/README.md)。

智能体资源按目标指定同仓库已有的 `windows_runtime_run_id`、`linux_runtime_run_id`、`macos_arm64_runtime_run_id`、`macos_x64_runtime_run_id`，对应 artifact 名为 `oneiron-runtime-win32-x64`、`oneiron-runtime-linux-x64`、`oneiron-runtime-darwin-arm64`、`oneiron-runtime-darwin-x64`。其 `runtime.tar` 根目录放 `postgres/` 和可选的 `hindsight-facts-v1-dev4/` 原件，保留符号链接及可执行权限。留空时构建摘要标明该目标仅提供应用。

Windows 在安装向导中单独列出随包的智能体选项，首次默认未选。只备数据库和 pgvector 时提供心智模式，附带 Hindsight 和 Python 时另支持普通模式。macOS 和 Linux 只在资源齐全时生成 Agent 和 Full，缺资源时构建摘要列明跳过的版本。工作流仅构建未签名介质，诊断探针跳过 GPU 与业务。

## 本机装配

在目标系统的仓库根目录操作。先备好 Node ≥ 22.19、锁文件对应的项目依赖（含开发依赖、已打补丁的 Pi SDK、目标架构的 `node-pty` 预编译文件）及 Rust 离线缓存。`npm run build` 生成同一版 GPUI release 和 `out/main/` 六个 Node 入口；基础版改用 `npm run build -- --without-creation`。

另建 `runtime/metadata/`，在 `runtime/node/` 放目标架构的 Node 原件和 `LICENSE`。用同架构宿主生成元数据（此步会执行指定 Node，只读取版本、平台、架构、ABI 和文件摘要）：

```powershell
# Windows PowerShell，ARM64 时将 x64 换为 arm64
node scripts/native-node-pty-cli.mjs --probe --platform win32 --arch x64 --node (Resolve-Path runtime/node/node.exe).Path | Out-File runtime/metadata/node-probe.json -Encoding utf8
```

```sh
# macOS，Intel 时将 arm64 换为 x64；使用单架构 Mach-O
node scripts/native-node-pty-cli.mjs --probe --platform darwin --arch arm64 --node "$PWD/runtime/node/bin/node" > runtime/metadata/node-probe.json
```

默认从 `lily.png` 生成多尺寸图标，可用 `runtime/Oneiron.ico` 或 `runtime/Oneiron.icns` 覆盖；[智能体运行包](../desktop-runtime/README.md)放在 `runtime/runtime-assets/stage2/` 下的 `postgres/` 和 `hindsight-facts-v1-dev4/`，使用对应平台和架构。

```sh
node scripts/desktop-package/package.mjs --runtime runtime --output oneiron-stage
```

输出目录须为新路径。默认读取 `native/gpui/target/release/oneiron[.exe]`，沿用环境或 `native/gpui/dev-runtime.local.json` 的 `CARGO_TARGET_DIR` 和环境变量 `CARGO_BUILD_TARGET`；自定义布局按构建日志传 `--binary`，`--main` 和 `--modules` 可分别指定 `out/main` 和 `node_modules`。装配只复制已备文件，保留本次入口引用的共享块，跳过旧块。

- Windows / Vulkan：生成命令行入口 `oneiron/oneiron.cmd` 和 `Oneiron.iss`，开始菜单通过 WScript/JScript 隐藏控制台。同一命令追加 `--installer` 调用 PATH 中的 Inno Setup 6.3+ `ISCC.exe`，生成当前用户安装包，默认安装到 `%LOCALAPPDATA%\Programs\oneiron`。
- macOS / Metal：生成 `image/Oneiron.app`。追加 `--installer` 使用系统 `hdiutil` 生成带 `/Applications` 链接的 DMG。

两种命令均只作本地装配。目标机启动、GPU、PTY、许可和正式发行需另行验收。

## 发布前交接

默认装配结果为 `release: blocked`。[签名和公证脚本](../desktop-sign/README.md)默认只输出计划。签名版先生成目录，省去 `--installer`，按目标架构核对 Node、PTY、GPUI、智能体运行包和依赖许可。`native/licenses/` 内含目标平台 GPUI 的 NOTICE 和 Apache 原文、实际装入的 Node 包声明 `target-node.json`。安装工作流另按目标记录 Cargo 普通依赖的许可声明 `target-rust.txt`。按实际装配清单补齐第三方声明，再分别授权签名、公证与发布。

- Windows：在签名机核对已有第三方签名，对自有 EXE、DLL 使用 Authenticode 和可信时间戳，先验内层再由 `ISCC.exe Oneiron.iss` 构建安装包。给安装包签名后用 `signtool verify /pa /all /v` 核验，并在干净用户下检查安装、升级和卸载。
- macOS：核对启动器、Node JIT、原生模块和内嵌工具的 Hardened Runtime 权限。用 Developer ID Application 按从内到外的顺序签名，核验应用包后生成并签名 DMG。在获准上传后使用 `xcrun notarytool submit` 和钥匙串配置文件提交，接受后用 `xcrun stapler staple`、`validate` 验证票据。离线检查 Gatekeeper 和首次启动。

证书、钥匙串和公证凭据留在签名机；手动 CI 仅运行无窗口检查。
