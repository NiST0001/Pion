# Oneiron · 第三方软件与服务声明

Oneiron 自有代码采用 [MIT](Pion-LICENSE.txt)，Copyright (c) 2026 Pion contributors。第三方组件保留原权利人、许可及适用的附加通知。以下清单覆盖源码输入和可选组件，具体安装内容随平台与功能选择而异。

## Pi、Node.js 与终端

- **Pi 1.10.0** — Copyright (c) 2026 Earendil Inc.，[MIT 原文](node/pi-1.10.0-LICENSE.txt)取自[上游 v1.10.0](https://github.com/earendil-works/pi/blob/v1.10.0/LICENSE)。Oneiron 修改了 SDK 的宿主接入、运行时与权限通信。Pi MCP 附 [Anthropic MCP SDK 通知](node/pi-mcp-modelcontextprotocol-notice.txt)，Pi Schema 附 TypeBox 通知（T11）。
- **Node.js** — 实际运行时自带的许可与嵌入组件通知见安装根的 `node/LICENSE`。当前 [npm 依赖清单](node-current.md)按锁定路径区分嵌套版本，T 编号对应[许可及通知正文](node-notices.txt)。同文合并，保留来源差异。三个 AWS 包对应上游 v3.1188.0 的根许可（T03）。`proxy-agent-negotiate` 1.1.0 的发布包和对应源码目录均未附独立版权行，T63 列出作者、源码及 MIT 标准条款。
- **终端** — [node-pty](node/node-pty-1.1.0-LICENSE.txt)、[winpty](node/winpty-LICENSE.txt) 与 [Microsoft Terminal](node/microsoft-terminal-v1.23.12811.0-LICENSE.txt) 分别保留通知。预编译组件按实际交付文件复核。

## 桌面、图形与字体

- [Rust 清单](rust-current.md)按 GPUI 锁文件覆盖所有目标、开发和构建依赖。外部条目以名称、版本及 Cargo 校验值关联[取证表](rust-selection.json)，许可和附加通知见 `rust/pkg/`。组合许可的 AND 条件同时适用。MPL 覆盖文件参见[源码与获取方式准备记录](SOURCE-OFFER.md)。
- **GPUI** — Zed `08cbb88a152c3751a43e853425a70e9f631a5918`，`gpui-pre-linux`、`gpui-pre-wgpu`、`gpui-pre-windows`、`gpui-pre-macos` 和 `gpui-pre-apple` 0.3.10，采用 [Apache-2.0](rust/pkg/gpui-pre-linux-0.3.10/LICENSE-APACHE)。Oneiron 将 Win32 和 AppKit 接入共用 WGPU，Apple 服务保留调度、钥匙串和温度通知。Oneiron 对 Wayland 键盘、异步剪贴板、文件拖放、指针交互和 WGPU 同帧合成、文字投影、玻璃重放作了修改。着色器另含 [Microsoft Terminal MIT 通知](assets/microsoft-terminal-MIT.txt)。
- **Naga 30.0.1** — Oneiron 修改了 Vulkan SPIR-V 布局处理。保留 [MIT](rust/pkg/naga-30.0.1/LICENSE.MIT) 和 [Apache-2.0](rust/pkg/naga-30.0.1/LICENSE.APACHE) 原文。
- **Wayland** — [协议许可](assets/wayland-protocols-COPYING.txt)、[xdg-shell](assets/wayland-xdg-shell-copyright.txt)、[wlr-layer-shell](assets/wayland-wlr-layer-shell-copyright.txt)。[KDE blur 协议原文](assets/wayland-plasma-blur.xml)及[版权声明](assets/wayland-plasma-blur-copyright.txt) 有独立 [LGPL-2.1-or-later 条款](assets/wayland-plasma-COPYING.LIB.txt)，生成绑定及再分发义务待核，当前阻断候选发行。
- **Noto Color Emoji** — Copyright 2013 Google LLC，[SIL Open Font License 1.1](../gpui/fonts/OFL.txt)。其余系统字体由用户环境提供。

## 可选智能体运行包

随附智能体的安装包在 `runtime-assets/stage2/postgres/licenses/` 提供 PostgreSQL 和 pgvector 许可。`hindsight-facts-v1-dev4/` 下的 `licenses/` 提供 Hindsight、Oneiron 许可和 `wheels.json` 安装记录。CPython 许可在 Windows 的 `python/LICENSE.txt`，macOS 和 Linux 的 `python/lib/python3.11/LICENSE.txt`。Python 包通知见 `python-packages/` 下各包的 `.dist-info`、[补充许可](memory-current.md)及 [MPL 源码下载](SOURCE-OFFER.md#python-packages)。

## 外部服务与用户素材

Oneiron 是独立项目。即梦、Codex、EvoLink 等名称仅用于说明兼容性，商标归各权利人所有，未宣称官方合作或背书。即梦适配通过用户单独安装并登录的 `jimeng-novel` 命令行工具工作，Oneiron 不附带该工具、账户或积分。服务的地区限制、授权、计费和输出用途以各方适用协议为准。用户应对上传的文件、肖像、声音和生成内容取得所需权利。系统 FFmpeg、编解码器及其他外部工具按实际取得的版本和许可使用。
