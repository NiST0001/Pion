# P2：GPUI 原型与 G2 定向验收

## 结论与范围

本文保留 P2 验收时的原型快照；后续新增的 P3 合成会话与未验 GUI 范围见 [P3 首轮记录](gpui-p3-chat-slice.md)。

P2/G2 已在本机 Linux Wayland 定向验收：niri `26.04 (8ed0da4)`、缩放 1、Fcitx5、RTX 5090 / Vulkan，驱动 `615.78.08`，GPUI 报告 `is_software_emulated=false`。输入/复制与复杂交互采用用户手动反馈；构建、进程、实际窗口像素分别留证。

这是纯内存 UI 原型。Agent、认证、模型、业务派发和真实 PTY 保持关闭；P1/G1 业务 sidecar 继续独立，真实业务 UI 沿 P3 接线。其他输入法/缩放/合成器、读屏软件、跨平台、性能与发行仍沿后续门验收。本轮未改桌面全局缩放或系统字体，所有测试窗口已正常关闭。

## 实现

已查看 `Ref_1.png`、`Ref_2.png`，提取深色底、细边框、强调色、窄轨和底部编辑区；参考图未复制为素材，装饰使用有界静态原生曲线。

- `native/gpui/src/shell.rs`：草稿、正文、控件、终端四页；子 Entity 常驻，切换只变投影。侧栏、诊断面板和外观仅在窗口内存保存，原 Pion 主题 ID/配置保持原样。
- `theme.rs` / `shell_layout.rs`：光潮、珍珠和显式高对比；共享按钮、真实焦点、面板让位策略。短窗编辑器紧凑显示，保留原输入实体；高对比移除背景曲线。
- `composer.rs`：复用 TextareaState、IME marked range、撤销/选区与剪贴板；Enter 仅预览，Shift+Enter 换行。保留 16 KiB 上限、完整草稿及旧预览，使用 Root 单份正文选择层。
- `lab_content.rs`：常驻 TextViewState 逐片 `push_str`，合成 Markdown、列表、表格、代码、思考和工具组。链接回调及 URI 图片加载封闭；隐藏/暂停退休 tick。行身份、实测布局锚点及手势/布局代际约束阅读补偿；行与图片占位禁止 flex 收缩。初次显示位于样本开头，主动选择暂停跟随，回底按钮或真正到达末尾才恢复跟随。
- `controls_lab.rs`：复用 Select、Popup、Dialog、ResizablePanelGroup；选项含分组、同名不同值及停用项，原生搜索输入保 IME，方向键/Escape/提交复核 marked range。弹层关闭后的焦点返回有活性/代际门，分栏草稿实体保留。独立菜单滚动和短窗容器滚动；本地固定 16×12 合成 PNG 经原生解码，无用户图片读取或外链。
- `terminal_lab.rs`：既定 `alacritty_terminal=0.26.0` 解析有界固定 VT 字节，80/60 列、整块/单字节回放；原生网格、SGR、宽字与组合字符、共享选择层和精确用户复制。双向滚动状态保留，OSC listener 丢弃事件；无 PTY、shell、终端输入或 URI/OSC 剪贴板动作。
- `gpu_diagnostics.rs`：只接纳 adapter 模块的有界诊断输出，记录真实选中的 API；面板明确为首帧 GPU 快照。窗口创建失败从事件循环执行器请求退出，再等诊断 sidecar 实际收口。

`PION_NATIVE_DEV_FIXTURE=draft|content|controls|terminal` 与 `PION_NATIVE_DEV_PALETTE=tidal|pearl|contrast` 只选择开发样本和局部外观；未知值明确拒绝。默认仍为草稿/光潮，探针绕过 GUI 选择，无业务能力增量。

源码依据为缓存中 gpui-base `0.8.1`、gpui-pre/platform `0.3.10` 及 Alacritty Terminal `0.26.0` 的对应公开源码。Cargo.lock 已加入原型终端依赖；依赖恢复到临时缓存，项目依赖与系统环境未安装更新。

## 分层验收

| 层次 | 实际证据 |
| --- | --- |
| 离线构建/策略 | 断网 bwrap、只读项目与工具链、临时 HOME/Cargo/target；最终构建无警告，15 项定向回归通过，含输入、菜单身份/停用语义、锚点几何、UTF-8 高亮、VT 分片与宽字、短窗策略及启动样本白名单。 |
| 诊断进程 | 最终 Node launcher 探针观察到握手、stopped、实际 child exit 和 stdout close；隔离 SDK/profile 目录保持空。 |
| 用户手动反馈 | 第一轮确认中文候选/Enter/Shift+Enter、撤销重做、预览复制、Unicode/换行及切页/外观后的草稿；第二轮告知 Fcitx5，反馈流式选择/复制、前插/增高/折叠/窄窗阅读、选择器/弹窗焦点/分栏、VT 列宽/分片/跨行复制及高对比“没有什么异常”。这属于手动反馈，未生成 OS 输入事件回放或剪贴板内容日志。 |
| 实际绘制 | 获得额外剪贴板覆盖同意后，仅按所属 PID/窗口 ID 截图。720×540 浮动窗口分别检查高对比控件/本地图片、光潮 VT/双向滚动条、珍珠 Markdown/中文/复合 emoji；首轮终端大窗为 2057×1382，首帧日志为 1714×1382。 |
| 真实退出 | 手动验收实例与各像素实例均有正常零码进程回执及 sidecar 实际收口日志。窗口创建失败回归为退出码 1，并先观察到 sidecar 正常收口。 |

### 发现与修正

1. 最小驱动映射先得到 llvmpipe；局部 NVIDIA 映射的 Vulkan/GL 都报告无兼容 surface formats。采用宿主正常只读驱动/运行布局与 GPU 设备后，实际选中 RTX 5090 / Vulkan。最小缺失项仍未知，软件路线和失败路线保留为独立证据；隔离 HOME/data/SDK 与网络命名空间保持，文件系统可见性未声明为凭据安全边界。
2. 上述失败暴露启动回调中的同步 quit 未退出事件循环。改为执行器请求 quit；同一失败布局回归获得非零退出和正常 sidecar 收口。修正前悬挂实例曾经精确 pidfd TERM，单列为强制终止，未计正常关闭。
3. 短窗补上控件/终端滚动条及紧凑编辑器；正文行和可变高度占位禁止压缩。初始正文从样本开头显示，后续实际 PNG 已确认 Markdown 字形绘制。
4. 系统无 emoji 字体，复合 emoji 初次显示缺字。用户另行批准临时官方字库后，以独立 FONTCONFIG_FILE 加载 Noto Color Emoji；复测显示 `👩🏽‍💻`，保中文及 `é`。该字体仅在测试临时根使用，系统配置与产品素材保持原样。

## 字体来源与发行边界

- 官方仓库：`https://github.com/googlefonts/noto-emoji`。
- 固定提交：`99701e07d3d1fe1bdbcdb14964547f0fd592966f`；文件 `2D/fonts/NotoColorEmoji.ttf`。旧的 `fonts/` 下载地址返回 404，随后按该提交 README 定位当前路径。
- 大小 10,730,124 字节；SHA-256 `15671215ab769fdc7162a045d56fd7d7e477c51b04e6b3c761d914d8fdd6cc44`。
- 同提交 `2D/fonts/LICENSE` 与字体 name table 均为 SIL OFL 1.1，版权记录为 Google。正式字体供应/打包、版权与许可清单仍保 P7/#9 门；本轮无字体分发构件。
- 普通开发启动依赖系统可用字形；本机测试额外字库是上述矩阵的明确前提，未将其自动装入系统。

## 本地证据

临时根 `/tmp/pion-gpui-p2.wdZF0c/`，后续可能清理；文档保留摘要：

- `g2-verify-final.log`、`g2-launcher-probe-final.log`；`g2-gui.log` 含实际 adapter/API、窗口 scale 和 sidecar 关闭。
- `g2-gui-startup-regression.json`、`g2-gui-manual-process.json`、各 `g2-*-process.json` 为实际回执；`g2-gui-failed-start-terminated.json` 单列修正前终止。
- `g2-draft-window.png`、`g2-terminal-window.png`、`g2-terminal-min-before.png` 留存初轮；`g2-controls-min-contrast.png`、`g2-terminal-min-tidal.png`、`g2-content-min-pearl-emoji-font.png` 为定向像素记录。
- `g2-font-origin.json`、`g2-font-OFL.txt`、`g2-fontconfig.conf` 为临时字体来源、许可及配置；无原剪贴板读取/恢复，截图按用户同意覆盖测试剪贴板。

当前缓存仍为该根的 `cargo`、`target`，本机忽略配置沿已安装工具链离线启动。未执行本轮 TypeScript 全项目检查、Electron GUI、远端/付费 provider、真实 PTY、安装或发布；构建/像素结果与完整产品兼容及性能分别验收。
