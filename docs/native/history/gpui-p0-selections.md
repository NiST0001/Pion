# GPUI P0：固定版本与许可候选

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](gpui-p0-decision-record.md)。

状态：**只读静态调查；候选待解析和验收，G0 保持开放**。本文的精确版本供后续建立可复现试验使用，尚未形成 Pion Cargo manifest/lockfile，也未证明兼容、实际构件内容或完整许可合规。目标为 Linux 原生 Wayland、无 X11/XWayland 回退及最终零 WebView；Linux 优先，Windows 和 macOS 均纳入交付并分别验收。

## 1. 发布包候选及来源

以下版本号是候选顶层精确约束，诸如 `=0.8.1` 表示建议的 Cargo 精确版本语义，实际 manifest 待实施。发行包的 `Cargo.toml` 展开了 workspace 继承；源码提交元数据用于追溯，仍需核验发行包完整性、内容与源码差异。各包声明许可仅为入口，完整依赖及资源审核另行进行。

| 候选 | 固定发布清单及静态观察 | 包声明许可与来源 |
| --- | --- | --- |
| `gpui-pre =0.3.10` | [发布清单](https://docs.rs/crate/gpui-pre/0.3.10/source/Cargo.toml)：edition 2024；未声明 `rust-version`；默认含 `font-kit`、`wayland`、`x11`、`windows-manifest`。 | Apache-2.0；包元数据的 Zed 源快照为 [`08cbb88a152c3751a43e853425a70e9f631a5918`](https://github.com/zed-industries/zed/tree/08cbb88a152c3751a43e853425a70e9f631a5918)。包身份为 `gpui-pre`，别名可叫 `gpui`。 |
| `gpui-pre-platform =0.3.10` | [发布清单](https://docs.rs/crate/gpui-pre-platform/0.3.10/source/Cargo.toml)：Linux 平台依赖禁用默认 features，`wayland` 转发至 `gpui-pre-linux/wayland`；Windows 依赖 `gpui-pre-windows` 并启用核心 `windows-manifest`。 | Apache-2.0；元数据指向同一 Zed 快照。平台入口候选独立显式启用 `wayland`，全部边仍须解析。 |
| `gpui-component =0.8.1`、`gpui-base =0.8.1` | [component 发布清单](https://docs.rs/crate/gpui-component/0.8.1/source/Cargo.toml)、[base 发布清单](https://docs.rs/crate/gpui-base/0.8.1/source/Cargo.toml)；两者均以默认 features 依赖 `gpui-pre =0.3.10`。component 的 `gpui-base`、`gpui-component-macros`、`gpui-kit-assets` 为 `0.8.1` 版本要求，非发布清单中的精确等号。 | 两包声明 Apache-2.0；发布包 `.cargo_vcs_info.json` 指向 Kit 固定提交 [`99576db58ec8103417c41a092e891b4022d24e7e`](https://github.com/longbridge/gpui-kit/tree/99576db58ec8103417c41a092e891b4022d24e7e)。相应 macros/assets 版本候选均为 `0.8.1`，须在实际图中约束和核验。 |
| `gpui-kit-assets =0.8.1` | [发布清单](https://docs.rs/crate/gpui-kit-assets/0.8.1/source/Cargo.toml)默认依赖 `gpui-pre =0.3.10`；发布包包含图标及 `LICENSE-LUCIDE`。 | 包声明 Apache-2.0；Lucide 及其他图标、字体和资源分别核来源、许可及分发告知，crate 许可字段仅作入口。发布元数据指向同一 Kit 提交。 |
| `gpui-pre-linux =0.3.10`、`gpui-pre-windows =0.3.10` | [Linux 清单](https://docs.rs/crate/gpui-pre-linux/0.3.10/source/Cargo.toml)默认含 wayland/x11；[Windows 清单](https://docs.rs/crate/gpui-pre-windows/0.3.10/source/Cargo.toml)含 Windows 平台实现及目标依赖。是否进入实际图由平台入口和其他依赖共同决定。 | 均声明 Apache-2.0；元数据指向同一 Zed 快照。存在 Windows 源码和目标边只说明有适配入口，发布质量须独立实机验收。 |

发布包静态下载内容的 SHA-256，作为后续复核线索，**尚未与 registry 校验值或上游签名交叉核实**：

```text
gpui-pre 0.3.10           df4b5f8d0c278308df2f11e0bfe0212dd77d7848ce1bdc4b9d513334414396f6
gpui-pre-platform 0.3.10  e8a7f07a15187e82ec76491492c7e3245db1b59633d3bedb00b828ffaf67c4b8
gpui-pre-linux 0.3.10     7c6ffd2dce7b75cce0bb3382994912f84c2a05389a4a236bb8bd72cb098fc083
gpui-pre-windows 0.3.10   80670f987b920fba019917b2e222ecf2b377f2a6d77872010c7d284c235837b3
gpui-component 0.8.1      46ce53430332e30f303364eaabfa10ed2aa23dfaf2a147e04370e0e9c423578b
gpui-base 0.8.1           d862bc8f2e27710039013d075ac4995892e9687ff207fa530f880cbcd513936f
gpui-component-macros 0.8.1 a512c830553e7dddc43c3f8faffc2d2d7bd24db21fe3dc1326dde9c470013768
gpui-kit-assets 0.8.1     c214017b45e5654665f18faa551f58a2c2c8d25efe6632b1a443ba8edf365e96
```

## 2. Wayland 路线与已知关键缺口

- 优先候选为 component/base 加显式平台入口；[gpui-kit 0.8.1 发布清单](https://docs.rs/crate/gpui-kit/0.8.1/source/Cargo.toml)的桌面平台依赖直接启用 `x11` 和 `wayland`。关闭 kit 自身默认 features 仍保留这条边；该 façade 暂排除出 Wayland-only 候选。
- component/base/assets 分别启用核心默认 features，故应用自己的 `default-features = false` 无法单独清除核心 `x11`。Cargo [feature 合并规则](https://doc.rust-lang.org/cargo/reference/features.html#feature-unification)适用于整个实际依赖图。核心 `x11` 在该版本转发 `scap?/x11`；仅凭名称无法证明 Linux X11 后端已入图，也无法排除其他传递边。
- 平台 `wayland` 转发 Linux 的 Wayland feature；Linux 后端的 `x11` 启用 `x11rb`、`xim` 等。`test-support` 也可能带入不同图。须逐目标、逐 profile 对普通、构建和开发依赖分别反查 platform/Linux feature、screen-capture/scap、X11 原生库和来源。
- [`select_backend`](https://docs.rs/crate/gpui-pre-linux/0.3.10/source/src/linux/display_connection.rs)静态选择 Wayland 后才考虑已启用的 X11；[Linux 入口](https://docs.rs/crate/gpui-pre-linux/0.3.10/source/src/gpui_linux.rs)及平台连接路径还需结合 headless 模式和启动代码核对。Pion 必须显式要求 Wayland，失败清晰报告并退出对应启动流程，禁止自动使用 X11/XWayland 或以 headless 冒充桌面启动成功。
- 如目标产物带不合要求的 X11 后端，需比较经审查的补丁/fork 或 core + 自建组件路线；改变上游代码、引入 fork 和实机分别取得授权。隔离探针已获得 Linux 编译与定向测试证据，目标依赖图未显示 X11 后端；锁含可选 X11 条目，release 构件与运行仍待核验，详见[探针证据](gpui-p0-probe-evidence.md)。
- [固定 Kit workspace](https://github.com/longbridge/gpui-kit/blob/99576db58ec8103417c41a092e891b4022d24e7e/Cargo.toml)同时列出 shell 和 webview；[shell](https://github.com/longbridge/gpui-kit/blob/99576db58ec8103417c41a092e891b4022d24e7e/crates/shell/Cargo.toml)默认含 webview，[webview](https://github.com/longbridge/gpui-kit/blob/99576db58ec8103417c41a092e891b4022d24e7e/crates/webview/Cargo.toml)使用 Wry。候选排除这两个入口；仍须审查 Rust、Node 生产图及最终包和运行，覆盖 Wry、WebKit、WebView2、CEF、Electron/Chromium 等。用户显式激活系统浏览器沿独立外链路径。

## 3. Rust 与终端候选

| 项目 | 固定候选与证据 | 未决边界 |
| --- | --- | --- |
| Rust | `1.98.1`、minimal profile；[对应 Zed 源快照的 rust-toolchain.toml](https://github.com/zed-industries/zed/blob/08cbb88a152c3751a43e853425a70e9f631a5918/rust-toolchain.toml)固定该版本，[Rust 官方 1.98.1 发布记录](https://github.com/rust-lang/rust/blob/1.98.1/RELEASES.md)可追溯。GPUI 包无 rust-version 声明，edition 2024 本身只提供语言版本下界。 | 这是上游快照工具链候选，未证明 crates.io 归一化包与 Pion 的所有传递依赖在 Linux/Windows 编译；目标三元组、系统库、Windows 工具链和实际 checksum 另行固定。无需照搬上游 wasm/musl targets。Rust 发行物及组件许可随实际分发方案审查。 |
| 已选终端引擎的版本候选 | 用户选定 `alacritty_terminal`；版本候选为 `=0.26.0`，[发布清单](https://docs.rs/crate/alacritty_terminal/0.26.0/source/Cargo.toml)声明 Apache-2.0、edition 2024、`rust-version = 1.85.0`；发布元数据指向 [`94e7c8874e526b1e67b349d9ba30ddf81669119e`](https://github.com/alacritty/alacritty/blob/94e7c8874e526b1e67b349d9ba30ddf81669119e/alacritty_terminal/Cargo.toml)。默认 `serde`；静态包 SHA-256 `bda177466b9524d59f1b12f0dd30b68696788e9992a7e959021c4a0ed96fcf59`。 | 引擎提供的状态机/API 与 GPUI 绘制、输入、选区、IME 及宽字符接线待评估。现有 Node PTY 接口传递字符串，缓存截断可能丢失恢复所需控制序列；原始字节协议、编码边界和状态快照需单独设计。其 Unix/Windows PTY 相关依赖并不意味着必须创建第二个 PTY owner。许可证、目标条件、默认 feature、完整依赖和 native linkage 待核验。 |
| 备选终端引擎 | `alacritty_terminal =0.25.1`，[发布清单](https://docs.rs/crate/alacritty_terminal/0.25.1/source/Cargo.toml)声明 Apache-2.0、edition 2024、`rust-version = 1.85.0`；发布元数据指向 [`12082407d9cb3384a2bd83c578e556ec3faa2c4d`](https://github.com/alacritty/alacritty/tree/12082407d9cb3384a2bd83c578e556ec3faa2c4d)，静态包 SHA-256 `46319972e74179d707445f64aaa2893bbf6a111de3a9af29b7eb382f8b39e282`。 | 只作明确比较的备选，API、功能和安全维护状态分别评估，禁止失败后静默降版。上游 Zed terminal 的 GPL 影响另审；Apache 声明也需完整传递许可复核。 |

## 4. Node 分发与当前构建

- 当前 [`package.json`](../../../package.json) 将 pi SDK 精确设为 `1.4.0`；[`package-lock.json`](../../../package-lock.json)已记录该 SDK、`node-pty 1.1.0`、Electron `44.9.3` 的 npm 解析，分别声明 MIT。SDK 条目声明 Node `>=22.19.0`。这些是现有 Electron 工程证据，尚非 GPUI 生产依赖锁或完整许可清单。
- 当前 `postinstall` 调用 `electron-builder install-app-deps`，按 Electron ABI 处理 `node-pty`；[`electron-builder.yml`](../../../electron-builder.yml)解包 `node_modules/**/*`、`out/main/**/*` 供系统 Node 使用，当前目标为 Linux AppImage/deb 和 Windows NSIS。[`pi-runtime.ts`](../../../src/main/pi-runtime.ts)记录系统 Node 读取真实磁盘路径，[`plugin-manager.ts`](../../../src/main/plugin-manager.ts)有 `execFileAsync('node', ...)` 路径。Electron/Vite 构建的保留或退役以迁移阶段实际接线为准。
- 用户已选择 GPUI 包随附固定版本 Node，并维护安全更新。**Node.js `v24.13.1`** 是当前实验候选，正式发行版本须结合安全维护状态和平台构件重新固定。宿主需将绝对可执行路径传递到 sidecar、SDK RPC、包管理及所有 worker；现有子进程是否全部接受指定路径仍待验证，简单调整 PATH 无法证明实际版本。
- [Node 官方 v24.13.1 发布目录](https://nodejs.org/dist/v24.13.1/)及 [SHASUMS256.txt](https://nodejs.org/dist/v24.13.1/SHASUMS256.txt)提供构件和校验值；文件的签名、下载来源及 Linux/Windows 目标架构须在获准发行流程核验。该版本的 [Node LICENSE](https://github.com/nodejs/node/blob/v24.13.1/LICENSE)包含 Node 许可和第三方条款；随包分发须逐项携带适用告知，审查实际二进制及插件依赖。
- 独立 Node 路线须按所选 Node ABI、OS 和架构重新确定 `node-pty` 原生模块、辅助文件及磁盘资源布局；现有 Electron ABI 重建结果需分别核验，Node ABI 兼容性须独立证明。验证 Windows 路径、shell/PTY、Node 安全更新与版本生命周期；包管理 CLI、SDK/扩展/MCP 派生进程及外部用户工具的版本要求逐项盘点。最终 GPUI 包退出 Electron/Chromium；零 WebView 检查覆盖所有 sidecar、资源和 helper。

## 5. 后续责任、验收与授权门

| 角色 | 待决/验收 | 授权门 |
| --- | --- | --- |
| 依赖与平台负责人 | 确认精确 manifest、registry checksum 与来源、生成并审阅 Cargo.lock；按 Linux/Windows target 分别追踪 features、host/build/dev 与可选依赖，核对平台后端、X11 和 WebView 来源。记录可复现命令、锁及未解析项。 | Cargo 解析如涉及安装/写入或执行验证，先获用户明确许可；无网络/缺缓存时保留未知。 |
| 原生 UI 与终端负责人 | 获准后验证组件 API、窗口、输入、Dock、IME、跨块选区和终端 fixture；Wayland 成功/失败/headless、无回退；Windows 窗口、IME、字体、PTY、通知及安装另行验收。 | 测试、类型检查、构建、安装和 GUI 各按项目授权规则，真实 PTY 与平台实机另行确认。 |
| 法务/发行负责人 | 完整递归审查 Cargo/npm、字体、Lucide、其他资源、系统原生库、Node 二进制及分发告知；固定上游修订、构件、完整性和维护方案，确认 GPL 边界及 fork 义务。 | fork、第三方再分发及发布前完成明确决定；推送、标签和发布另获授权。 |
| Node/宿主负责人 | 根据已选随包策略固定发行版本，验证路径传递、实际 ABI、SDK/插件/worker 进程树、隔离数据根与真实退出；按实际生产图复核零 WebView。 | 安装、执行、数据迁移、认证和真实服务分别获准；默认使用隔离数据，禁止读取或迁移用户凭据。 |
| 集成人/产品负责人 | 汇总静态与实证结果，决定 Node 策略和方案；关键依赖、许可或 Wayland 路线缺口关闭前保留 G0 阻塞，Windows/macOS 分别验收与零 WebView 维持硬门。 | 任何变更既定产品边界或共享原数据须经用户明确决定。 |

本文件初查仅检查上游固定发布包/源码和当前仓库静态文件；后续隔离 Cargo 解析、编译和定向测试见[探针证据](gpui-p0-probe-evidence.md)，传递许可声明见[许可清单](../licenses/gpui-p0-license-evidence.md)。GUI、真实平台及完整许可审核仍待验；未读取用户凭据。上游源码元数据、包清单、包字节哈希和实际签名/完整性、运行表现、完整许可审核分别是不同证据。
