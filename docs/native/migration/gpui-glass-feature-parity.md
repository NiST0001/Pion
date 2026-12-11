# GPUI 玻璃工作区：全功能迁移清单

以[迁移计划](gpui-migration-plan.md)、[基线功能矩阵](../history/gpui-p0-feature-matrix.md)和[功能约束](../../feature-contracts.md)为范围。`9d038715` 是 P3/P4 旧 UI 与适配器对照点；P5–P7 晚于该提交，沿各阶段文档及 `352f95c3` 的后续适配器追溯，重组后的 Node 路径见下。迁移行为和 owner，保留[当前玻璃壳](../gpui-glass-composer.md)，避免整体恢复旧 Root。

**证据分账：** `接线`＝本次静态读到玻璃 Root 的调用/消费路径；`保留`＝当前库、协议、服务或工具源码可复用，尚缺对应玻璃入口或消费；`缺口`＝当前表面/协调器待接；`撤除`＝有计划依据的主动退出。旧快照收据只在链接中引用。后续分别记录当前定向回归/mock、构件/ABI、实际进程及正常关闭、GUI（含焦点/IME/几何）、外部服务与发行；注明快照、平台、场景和失败/未知。以下复选框是迁移或验收待办，下方分别标记当前实现与后续验收。

**当前入口**见 [GPUI 切换台账](../gpui-transition-ledger.md)：`./dev.sh`、npm dev/start 仅启 GPUI，普通启动沿用 Pion profile 与 Pi 根。Vite 只构建 Node 服务。`--branch` 直接调用所选工作树的 `scripts/dev-native.mjs`；缺原生入口即停止。下文按阶段保留接线及旧收据，不作为当前发行或实窗验收。

## 本批入口覆盖（仅源码）

以下为当前工作树静态核对；「接线」仅表示读到玻璃入口和处理路径。「占位」为有意保留的静态项。本批未执行构建、测试、应用启动或 GUI 验收；下方旧阶段的构件、回归、实进程与窗口收据各守原快照。详细边界见[当前功能约束](../../feature-contracts.md#当前-gpui-玻璃入口补迁仅源码)。

| 编号 | 分类 | 当前入口和边界 |
|---|---|---|
| #91 | 接线（安全元数据） | `/debug` → `backend_workspace/command_reading.rs`：旧 Electron 诊断页显示 RPC 子进程原始 stderr；玻璃仅显示白名单状态快照，省略原始 stderr、路径、凭据及任意错误文本。与启动诊断 sidecar、F12 外观面板分开。 |
| #92–96 | 接线 | `glass_window/project_picker.rs`、`backend_workspace/project_picker.rs`、`sidebar/`：项目登记、显式选择目录与确认移除登记，沿已有工作区接管切换；会话搜索、状态筛选和排序、收藏、归档/整理沿所属快照和 Store，移除项目记录保留目录及会话。 |
| #104–105 | 接线（有限投影） | `assistant-error.ts`、`backend_chat.rs`、`chat_view.rs`：助手错误沿终态条目的分类提示显示，原始诊断留宿主；压缩分隔只来自真实 SDK 历史条目，运行时通知触发刷新。 |
| #106–108 | 接线 | `media_dialog.rs`、`clipboard_attachment.rs`：草稿媒体按实际顺序编号，单击/键盘预览有界私有快照，双击或显式操作插入所属引用；Linux PNG 剪贴板沿预览、选新路径、无覆盖保存、准备附件。 |
| #110 | 接线 | `history_rail.rs`：按真实索引显示用户消息预览与位置标记，显式激活沿历史协调器跳转，预览本身只读。 |
| #112–114 | 接线 | `p4_verification.rs`、`business/verification.ts`：所属运行的有界输出尾部，项目自动验证/修复策略，以及明确确认后向所属会话请求 Agent 修复；保原服务执行/取消及真实收尾门。 |
| #115–117 | 接线（本地只读） | `p4_git_history_view.rs`：提交图分页、拓扑连线、分支/标签和 HEAD，已加载提交可查看完整 Hash、标题、作者、日期与父提交。无 fetch 或 Git 写入。 |
| #120 | 接线（Wayland 请求） | `topbar.rs`、`glass_window.rs`：最小化、最大化/还原按钮与 `Ctrl+Shift+F9` / `Ctrl+Shift+F10` 共用窗口动作；受合成器能力与模态门控，最大化/还原沿窗口已确认状态。正常关闭沿原生命周期。 |
| #121–122 | 接线 | `/session` 与 `/hotkeys` → `backend_commands.rs`、`backend_workspace/command_reading.rs`：会话信息沿已核验的当前空闲 SDK 会话，统计范围含全部分支及压缩前条目；键位只列当前玻璃接线，不沿用 Pi TUI 列表。 |
| #118–119 | 源码与整合交接，实窗待验 | 「设置 → 外观 → 主题」沿原 Store 真实选择五主题，确认显示回包交工作区采用；F12 参数偏好独立。旧 OS 材质沿现有 F12 Screen 替代入口，平台范围保持。见[设置补齐](../history/gpui-settings-completion.md)。 |

## P3 · 聊天、交互恢复、历史

- [ ] **聊天基线（接线，待验）**：`native/gpui/src/{glass_window,backend_workspace,backend_chat,backend_interactions,chat_view,composer_view}.rs` 接单 cwd 会话列表、最新历史；[原生开发入口](../../development.md#当前玻璃工作区显式业务入口)以 GPUI 工作树的 `./dev.sh` 启动；`--binary` 可复用已有 Rust 二进制。`./dev.sh --probe-only`、内部 `node scripts/dev-native.mjs --diagnostics` 及完整显式业务路径覆盖均跳过默认 Node 构建与状态装配；手动业务路径覆盖须在内部启动器加 `--interactive` 才准入发送、流式回复、停止及当前会话权限/提问。保留信任、模式、同后端空闲及真实收尾门；冷会话可读，「继续会话」已接：先核历史和信任，再等所属后端空闲与原分支模式。Rust/G1 与 Node 定向回归通过，真实进程和 GUI 回执待验。旧 `read_only_view.rs` / `conversation_pane.rs` 对照见 [G3 冻结范围](../history/gpui-p3-g3-acceptance.md)。
- [ ] **高级历史（显式分页接线，待验）**：当前玻璃对话复用已有按钮样式和 G1 `HistoryBrowser`，接入「更早」「更晚」「回到最新」及进程内滚动持位。重叠页沿实测行顶与真实 SDK 条目补偿；切换、隐藏、视口移动或失败时保原页，实际 pending 等原回执。消息索引现按实际 SDK 条目跳转，主动向边缘滚动或按键可翻页；跨页实时消息按真实落盘身份合并并复用行，阅读旧页保留位置。定向回归通过，实窗滚动与焦点另验。历史与实时行已接 SDK 用户消息时钟及所属轮末回执；当前页可拖选已绘出的正文并显式复制。跨重启阅读已接 `reading.get/set`：交互 profile 保存实测用户行/逻辑像素偏移和最新页末尾意图，按实际索引/布局恢复；已接旧参考系转换及多个重叠页的实测接力，用户滚动优先；实窗重启验收独立跟踪。[历史矩阵](../history/gpui-p3-history-browser.md)
- [ ] **交互补齐（部分接线）**：沿用当前草稿/会话状态库及 `src/host/native/{conversation,media}/`。已接现有会话与独立 UUID 新会话的草稿、元数据分页目录、图片及引用原子恢复和首发清稿。附件源码沿既有「＋」picker 准备 PNG/JPEG 和支持的项目内文本引用，核发起时捕获的归属、选择和完整草稿回执，IME 预编辑期间拒绝采用。既有工作区动作「附件与引用」打开对话框，可预览图片或移除条目；含正文时须明确确认，先在编辑器移除，再等既有草稿 CAS 的精确保存回执，才可尝试释放私有快照。原字节留 Node，缩略图为独立有界派生物；仅明确 Send 消费 opaque 收据。归属失效退休意图，已发请求仍沿原 owner 收口，无自动重试，草稿媒体操作无 SDK 启动、模型调用或认证。行内 `@` 文本引用已接显式查找与插入；队列已接列表、指定移除、手动派发及取回编辑，原文与有序图片只采用到匹配的空草稿。侧栏待处理请求可显式跳转；跨项目按原请求从既有后端核对目标并打开只读视图，权限处理独立。实窗焦点与 IME 单独验收。[交互矩阵](../history/gpui-p3-conversation.md)

- [ ] **斜杠命令（首批已接，实窗待验）**：复用玻璃补全；精确核心名称单独分派。已接 `/new`、`/resume`（当前项目历史选择器）、`/clone`（确认复制，随后可选打开副本）、`/plan`（新草稿或已核验的空闲会话）、`/yolo`（开启须确认）、`/hotkeys`、`/name` 和 `/session`（恢复后的空闲会话）。`/model`、`/thinking` 已接现有模型服务及玻璃选择器；冷态浏览目录，已核运行时可分页选择并确认应用。首发明确缺模型后可保留同一草稿，选好可用模型后手动发送。构件和启动器及命令路由定向回归通过；GUI、真实回复与其他命令各自待验。

## P4 · 工作台、业务设置、全局认证

当前设置分类、自动局部读取、确认回包采用及逐页覆盖见[设置补齐](../history/gpui-settings-completion.md)；最终定向验证及实窗待父补回执。以下旧快照收据保持所属范围，P4 Refresh-only 与旧认证／费用授权继续分层。

- **#86 退役**：Electron 与 GPUI 均移除 Pion 独立 `/agents` 工作流，从功能对齐和业务验收范围中撤出。普通子代理、任务历史、`/verify` 保留，旧工作流数据原地保留。下列 P2 工作台收据仅覆盖退役前快照。
- [x] **任务面板 P2 工作台（退役前快照，业务实窗待验）**：交互聊天页顶栏下方「业务工作台」挂载模型、能力、任务、Git、工作流、会话、用量、命令八页。任务详情支持只读子会话；会话整理及收藏接隔离 profile，复制／分叉结果需明确打开并核对原草稿；Git 与工作流变更沿原宿主授权。历史与实时助手正文共用原生 Markdown。`/stats`、设置与认证命令只导航；`/export`、`/compact`、`/copy` 分别沿所属会话与专用端口处理。已通过离线构建、类型检查及定向回归；实窗、系统剪贴板与真实仓库／工作流效果另验。[P4 固定矩阵](gpui-p4-final-matrix.md)
- [x] **提供商显示偏好（已接，实窗待验）**：玻璃会话的「提供商设置」分页显示公开目录、配置状态和当前可见性。明确确认后按全局快照、原页与提供商 ID 保存，并以刷新后的同行核对结果。显示偏好独立于账号及当前模型。离线构建、类型检查及定向回归通过。
- [ ] **提供商认证（部分接线）**：玻璃「提供商登录管理」打开只读缓存状态；显式准备目录、确认登录／登出、打开所属授权链接、选择公开选项及取消登录沿既有全局认证服务。跨会话保留操作，迟到快照按修订丢弃。自由文本与验证码挑战已接专用遮罩输入框；明确提交时核对原操作与请求，隐藏或失焦后清空输入。设备码由用户显式显示，仅取当前操作的原始回执，隐藏或请求退休时清除。实窗焦点与真实服务验收待补。

## P5 · 插件商店、外链

- [ ] **插件（源码已迁移）**：「业务工作台 → 插件」已接 `src/host/native/business/plugins.ts`，复用 [P5 商店](../history/gpui-p5-native-store.md)所列 `PluginsPanel`，分缓存快照/显式目录刷新/已安装/变更。全局 `target:null`，owner 与一次性风险确认绑定精确用户级 source；未知操作保原记录，无自动重试。项目级安装沿原范围留外。
- [ ] **普通外链（源码已接，实窗待验）**：当前主窗实际助手 Markdown 链接由主键／中键点击，经所属会话、分支、正文及窗口核验后走 `resources.open`；商店使用当前目录快照中的官方链接。两者共享普通系统 opener，缺服务或失败显示提示；无自动预览，只读子会话无导航，OAuth 继续独立。[P5 外链与布局](../history/gpui-p5-native-store.md#系统外链)

## P6 · 终端、系统能力

- [ ] **终端（源码已迁移）**：复用 `src/main/terminal-service.ts`、`src/host/native/business/terminal.ts`、私有 `node-pty` loader、`p6_terminal_state.rs` 与 `terminal_grid.rs`；Terminal 窗格已挂载常驻终端 Entity 和画布，衔接真实 cwd、增量/重置、输入和关闭。隐藏保进程，原 onExit 才收口终端活槽；缺私有 ABI 端口显示 unavailable，shell 权限独立于 Agent。[P6 待验矩阵](../history/gpui-p6-terminal-system.md#待验矩阵)
- [ ] **系统（部分接线）**：保留当前 `system/file_picker.rs` 的窗口 owner；复用 `p6_system.rs`、`native_clipboard.rs`、`src/host/native/system/notifications.ts`，已接文本复制、PNG 剪贴板图片无覆盖保存后准备附件，以及通知开关、投递和关闭。逐平台验收窗口操作、焦点、取消、未知收尾、外观与无障碍回退。ComputerUse 默认关闭，沿[独立硬门](gpui-migration-plan.md#54-computeruse-迁移硬门)，不随 P6 打开。

## P7 · 数据、布局、候选交付

- [ ] **数据与显示（源码已迁移）**：复用 `src/host/native/{migration,system/display-settings.ts}`、`p7_display*.rs`、`p7_dock.rs`；`display.read` / `display.collections` 已有协议，补玻璃 Root 采用、显示/收藏/排序、paint 后阅读恢复与真实窗格消费。`dock_host.rs` / `dock_view.rs` 业务路径已接共享五叶树、独立显隐、玻璃分隔条和常驻 Git/Terminal；诊断布局和 F12 Store 独立保留。业务读沿 `display.read`，显式修改经 `display.layout.set` 和当前 profile writer 保存至 `nativeDockV1`，保留源快照；缺失仅读不创建，坏读保源，旧树沿共享 converter。重启验证限临时合成 Store，实窗未验。[离线导入入口](gpui-offline-import.md)按显式源、审阅后的计划和新目标执行；凭据与 SDK 会话留在原处。
- [ ] **交付（工具已迁移；用户要求仅迁移，最终包验收暂缓）**：`scripts/native-{data-migration,package,launch,install,performance,webview-audit}.mjs` 和 `.github/workflows/native-candidate.yml` 是工具源码。候选字节/实际平台 ABI、四层零 WebView、同机进程树性能、[许可与随包证据](../licenses/gpui-license-closure.md)、并列安装/维护、默认切换与发行各自收据；沿 [P7 交付矩阵](gpui-p7-delivery.md)追踪。

## 有意撤除与暂缓

- [ ] **撤除回归**：保持浏览器面板、网页商店、guest/WebView 入口退出；旧布局只读剪除 browser 叶，初读不写回，旧 partition 数据保留。旧背景 renderer/调试控件沿玻璃重建退出，F12 保留。诊断 fixture 与旧 shell 外观不列作业务行为；当前缺失的业务入口仍在上表跟踪。[P5 删除清单](gpui-migration-plan.md#7-浏览器删除与旧布局兼容清单)
- [ ] **暂缓**：候选、系统默认启动器切换及正式发布仍待 G7；旧 Electron 已退出当前源码开发入口。无静默迁移认证/SDK 会话/包配置、清理旧源或释放旧未知实例。

### P1 开发启动核验

- [从 main 交接开发分支](../history/gpui-branch-handoff.md)：本机已有改动的启动器可交接到目标 GPUI 工作树；已提交的旧 main 入口需要合入文中补丁。
- [首帧冷暖实测](../history/gpui-startup-first-frame.md)：隔离 Wayland 诊断窗口的冷／暖启动至提交分别为 306.93／2.38 秒，主要差异集中在 `Renderer::new_shared`。这项记录用于定位，启动耗时优化另行实施。

## 窄 owner 与授权

- **玻璃 UI**：Root 负责挂载、焦点、可见性；各实体只管理所属 UI 意图/回执。复用现有控件、宿主帧时钟和材质；亮度反馈渐亮渐暗、反向续接，失去所属即退休；减少动效与强制色彩保留静态提示。高级历史首片由历史协调器持 route、epoch、selection revision 与票据，沿既有读通路；无需新增 Node 协议或渲染器。
- **Node/业务**：沿 `agent-sidecar.ts` → `agent-service.ts` → 既有 Store/services，保显式根、严格只读白名单、交互准入及独立全局/会话 scope。拒绝迟到采用，原 pending 持到实际收口；停止、超时、隐藏都不释放未知 owner。OS 端口与候选工具各持其 helper/ABI/事务，不回退 Electron 或默认 profile。
- **验收/授权**：本页未执行 tests、types、build、GUI 或业务动作。后续按目标独立获准：测试/构件、业务 GUI、真实 profile/写盘、真实模型/费用及认证、联网/外链及第三方包变更、Git 副作用、OS picker/剪贴板/通知/PTY、安装/切换/发行；现有外观预览许可仅限原范围。默认先用隔离只读范围，权限不从导航、设置页或旧收据继承。
