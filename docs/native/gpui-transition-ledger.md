# GPUI 唯一桌面前端：切换台账

**开发入口已定，交付仍阻断。** 本页定义当前入口和保留边界；迁移计划、功能矩阵与构件/窗口收据保留原快照。旧桌面对照核自切换前 `6280ed10`（`src/renderer/`、`src/preload/`、`src/main/index.ts`、`package.json`、`electron.vite.config.ts`、`electron-builder.yml`、安装脚本和 CI），更早的浏览器行为以 [P0 盘点](history/gpui-p0-feature-matrix.md) 为准。GPUI 一栏记录可追溯的源码接线；细项见[入口补迁](migration/glass-entrypoint-followup.md)、[玻璃迁移矩阵](migration/gpui-glass-feature-parity.md)与[日常行为记录](history/gpui-daily-behavior-parity.md)。接线、运行与签收分开记账。

## 当前契约

- `./dev.sh`、`npm run dev`、`npm start`（`npm run start`）均进入 GPUI 开发启动；缺原生入口或启动失败直接报错，无 Electron UI、预览或回退。`--branch` 直接调用所选工作树的 `scripts/dev-native.mjs`；缺原生入口即停止。显式诊断和无窗口探针各自独立。
- `npm run build` 准备 GPUI Rust 桌面目标 `oneiron` 和 Node 后端，不启动窗口、不安装或打包。Vite 仅构建 Node 服务入口与共享 ESM 块，无 Electron main 窗口、preload 或 Web renderer。日常 GPUI 仍需 **Node、Pi SDK 和业务 `agent-sidecar`**：Rust 经私有版本化管道连接 sidecar，后者复用 AgentBridge、策略、Store、Git、验证、认证与终端服务，按需启动 SDK runtime。`--binary` 只复用指定的本地 Rust 开发构件，仍须准备相配的 Node 业务端。内部二进制要求显式 Node 与诊断入口，缺完整业务路径时仅进入诊断。
- `npm run install:local` 或 `bash scripts/install-local.sh` 执行 Linux Wayland [本机安装](../development.md#本机安装linux-wayland)，按当前版本替换本机 GPUI 程序与默认入口，无程序备份。源码开发、显式本机安装与 P7 发行候选分开。
- **Oneiron 沿用原数据。** 桌面进程和安装命令统一为 `oneiron`，移除旧版 `pion` 启动脚本，保留环境变量和内部 ID；内置工具以 `oneiron_*` 注册，兼容旧会话和能力偏好；历史快照和法律署名保留原名。普通开发入口沿用 `PION_USER_DATA_DIR` → 绝对 `$XDG_CONFIG_HOME/oneiron` → `~/.config/oneiron`，Pi 根沿 `PI_CODING_AGENT_DIR` 或 `~/.pi/agent`。切换前端不搬迁、复制、重置或删除原有配置、草稿、历史、用量、Pi 会话/凭据/包配置、旧工作流/角色 worktree 和 Chromium 存储。日常业务保存与 SDK 自身格式处理仍沿原 owner；[显式离线导入](migration/gpui-offline-import.md)是独立 CLI，非升级前置。

## 旧桌面 → 当前源码：能力与取舍

| 切换前的 Electron 能力或 UX | GPUI 接线、退役或保留缺口 |
| --- | --- |
| React `Composer`/`ChatTimeline`/Markdown：流式回复、工具/图片、代码复制、文字选区、轮次时间、发送/steer/队列、草稿与引用；DOM 历史分页、锚点、回底 | `composer_view`、`chat_view`、`backend_interactions`、`backend_chat`、`history_rail`；交互历史用分块传输的完整分支缓存，滚动和定位在本地。工具详情/公开思考/媒体为有界投影，原数据留宿主；旧行内按钮、DOM 动画/选择细节及剪贴板格式不作逐项等价承诺。 |
| React `Sidebar`、`SessionFolderTree`/归档、工作树切换，Git diff/提交图、布局比例和显隐；任务、子代理、用量、`/verify` | `sidebar`、`p4_sessions`、`dock_host`/`p7_dock`、`p4_git*`、`p4_tasks`、`p4_usage`、`p4_verification` 复用领域服务；工作区与设置导航重排，旧控件位置不沿用。混合拖排、跨重启持位、真实 Git/验证效果待相应验收。 |
| React 模型、能力、提供商/认证、权限与提问设置；`useSlashCommands`、`DiagnosticsPage` 的原始 RPC stderr | `p4_models`、`p4_capabilities`、`p4_auth`、`backend_interactions`、`backend_commands`；`/quit` 走正常退出，`/changelog` 读取本机 Pi SDK 更新日志。`/debug` 只显示白名单状态和有界 stderr 分类，原文留宿主；`/session`、`/hotkeys` 使用当前会话/键位，目录补全不代表命令已接。真实登录、服务、收费及交互焦点独立验收。 |
| xterm + Electron ABI `node-pty`；Electron 文件选择、剪贴板、通知、窗口 chrome | `terminal_pane`/`terminal_grid` + 原 `TerminalService`（Node ABI）；GPUI 系统端口、Linux `notify-send`、Wayland 窗口请求。终端 ABI/VT/关闭、picker/剪贴板/通知及合成器效果需实证；ComputerUse 旧 Electron 开发实验不随切换启用，GPUI 保持默认关闭。 |
| React 持久主题（含 `division-dark`）、窗口材质与高对比/动效回退；Electron Windows DWM acrylic、macOS vibrancy、KWin X11 blur hint、Linux alpha | `glass_window` + `raytrace`/`gpui-wgpu` 的共享 surface 玻璃与独立 F12 偏好。实际持久主题应用仍暂缓（主题项为占位）；旧主题数据保留。无旧平台材质或 X11/XWayland 回退承诺，IME、键盘、缩放、读屏、减少动效/强制色彩和画质仍需平台验证。 |
| 早期浏览器面板、网页商店与 guest/WebView（切换前对照宿主已拒绝 guest） | **主动退役。** `p5_plugins`/`business/plugins.ts` 接原生用户级目录与包管理；有界 HTTP(S) 外链交系统，OAuth 另走所属认证操作；兼容旧布局剪除 browser 叶，初读不写回。独立 `/agents` 工作流亦已退役，普通子代理、任务历史、`/verify` 保留。旧背景 renderer/调试控件、迁移快照界面和独立命令台退出；普通会话导出、输入框斜杠命令、显式离线 CLI 保留。 |
| `electron-vite` 的 main/preload/renderer，electron-builder Linux AppImage/deb 和 Windows NSIS；`asarUnpack` 与按目标暂存的系统 Node，Electron ABI 重建；本地安装脚本生成启动器/桌面项，Playwright Electron/CDP 和旧 quality/release | **退出当前入口。** 旧 npm `dist*`、Electron 版安装脚本、`test:e2e`/CDP、旧打包和 tag 发布流程只供历史追溯。CI 的 Node 测试平台与 GPUI 窗口支持分开记账。GPUI 当前开发目标为 Linux Wayland；P0/macOS 探针、平台枚举、旧 Windows/Linux 包目标均无现行 GPUI 二进制支持含义。P7 有候选工具源码（独立 Node/SDK、服务块、原生模块/ABI 和 notices），候选及正式发布仍阻断，本机入口仅限当前用户，标准安装包及跨平台发行另验。 |

## 未签收

- G3 等签收仅限各自冻结快照。G4–G6 实窗联合验收、正常关闭与未知资源、平台/ABI、真实数据回退、同机进程树性能，以及真实认证/模型/费用、外链/第三方包、Git 和 OS 副作用仍分项取证与授权。
- G7 需实际候选构件/哈希/目标平台运行、源码/依赖/构件/运行四层零 WebView 检查、安装/升级/卸载/默认切换实证，以及 [许可与 notices](licenses/gpui-license-closure.md)（实际 Node/Rust/字体/素材、上游原文、应附源码/offer、目标依赖与签名）。保留 [MIT](../../LICENSE) 和[原生第三方通知](../../native/licenses/README.md)；前端清理不解除随包义务。见 [P7 交付门](migration/gpui-p7-delivery.md)。
- 本台账仅静态核对；未执行安装、测试、构建、GUI 或网络操作，未新增运行证据或批准。
