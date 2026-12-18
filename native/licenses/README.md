# Native license evidence

当前版本先看 [Oneiron 第三方声明](THIRD_PARTY_NOTICES.md)、[Node](node-current.md)、[GPUI Rust](rust-current.md) 和[可选记忆运行包](memory-current.md)。下列 selection 文件保留各自取证快照。

这些原文和选择账本是固定来源的审查输入，最终分发需按实际目标选用并保持版权、完整许可、适用 NOTICE、修改及对应源码。

- `rust-selection.json`：取证时 Cargo.lock 的跨目标上界；`rust/pkg/` 保存经校验归档或固定 upstream 的文本。`standard_reference` 是单独标注的 SPDX 参考，并非上游随附版权声明。
- 本地 [Naga 源码与修改说明](../naga/PION.md) 保留与锁定归档一致的 MIT 和 Apache-2.0 原文。原账本记录上游归档；候选另核实际本地补丁的源码与通知。
- `node-selection.json`、`node/`：历史 Node/SDK/PTY 来源及通知；Pi 1.10.0 另附对应 tag 的根许可；系统 Node 文本仅对应静态记录中的版本，未来选定二进制另核。
- `assets-selection.json`、`assets/`：空 AssetSource、内置 Noto Color Emoji（[OFL-1.1 与版权原文](../gpui/fonts/OFL.txt)）和 shader 补充通知。旧 `controls-synthetic.png` 未获新的授权声明，已退出活动引用，禁止进入产品候选及未经核准的源发行包。

`metadata/license-evidence.json` 是实际候选需要的新输入；每项许可正文及 MPL source/offer 须映射到候选 `licenses/` 的真实文件与 hash。本目录的存在和标准参考不授予额外权利，也无法律/发行批准含义。当前 release 固定 blocked。状态和剩余门见[原生许可闭环记录](../../docs/native/licenses/gpui-license-closure.md)。
