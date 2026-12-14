# Oneiron 工作树代码审查：清理、复用、性能与拆分

## 优化进展

- 清理：移除失联的 Bot 轨道、FPS、停止转发文件和下表无调用的函数，取消冗余参数。F12 仅过滤旧侧栏灯位，沿原编号读写偏好。
- 拆分：[窗口与业务模块](../../../native/gpui/README.md#当前源码组织)分出按键、视口、草稿、目录行和侧栏投影，八个 Rust 测试模块迁入同名子目录。[运行事件](../../../src/main/agent/agent-bridge/run-events.ts)独立更新原 RunStore。整数上界、对象判断与切换时的显示清理各用一处实现。
- 热点：按目录行位置、整理快照、队列动作及提供商索引查找；复用搜索标签、归档和插件匹配；多源目录共用一个等待者。原生运行统计合并变更信号；[玻璃分层](../../../native/raytrace/src/renderer_layered.rs)按同一实测布局规划一次。
- 资源：根目录 `art/` 留在本机并忽略。界面按字体族匹配，离线字体测试复用仓内 Noto Color Emoji。许可、固定来源补丁、显式路径和历史记录保留。

## 定向对照

以 `f697663d` 为 A、当前源码为 B，隔离合成数据，预热后九轮交替取中位数。下表只计 CPU 子操作，未测实际整帧和模型响应。

| 场景 | A | B 首次建索引并取值 | B 复用 |
| --- | ---: | ---: | ---: |
| 1,000 条平铺会话，取有序行、身份及标题 | 600.32 µs | 62.42 µs | 26.38 µs |
| 1,000 条会话，一个待处理目标，按 cwd 和路径取路由及标题 | 50.64 µs | 48.21 µs | 0.043 µs |

Rust 隔离夹具用 `rustc -O` 编译两版索引和查询代码，按 `(i × 719) % 1000` 排列同长度路径，先核对两侧返回值。每轮整理树各 15 次；待处理旧表及重建各 100 次，复用 20,000 次。未计 GPUI、磁盘与目录发现。

Node 用两版 `RunStore`、同一份 64 KiB ASCII 输入和 256 条工具记录，模拟无返回值的原生更新，每轮 40 次。每次 `structuredClone` 从 4 次降至 2 次，耗时 0.4002 → 0.2011 ms。核对通知次数及最终记录，落盘在计时区间外。

历史任务夹具改用实际分支快照入口；以[当前回执规则](../../native-tool-receipt-lifecycle.md)验证大批量、归档失败和跨轮去重。旧工具数与插件额外字段断言沿当前契约更新，保留来源、作用域和非法输入用例。

本轮通过 Node 两套 TypeScript 检查、相关 Vitest 回归、GPUI 离线开发目标检查与无窗口回归。分层另核着色器、显存核算及 Vulkan 离屏的三源遮挡、附件排序、直视灯和侧栏文字。未跑全仓测试，实窗交互、整帧耗时与发行验收另列。取消跟踪前后核对 `art/` 全部本地文件的 SHA-256，原先跟踪的 22 项合计 170,897,878 字节，历史提交保留。

## 审查快照

下文为优化前基线：`feature/gpui-migration` 的 `f697663d` 加当时工作树（含新归档页）。路径相对仓库根，文件、行号、规模与建议均按审查时记录。外部接口、依赖及其余拆分候选仍需按实际调用逐项评估。

## 原审查优先项

1. **侧栏有待处理请求时，省掉重复的全目录计算。** 只要有一条待处理，根视图重新绘制就可能为全部会话重建查找表。先测长列表里挂一条请求的空闲、滚动和呼吸灯场景。
2. **整理页按快照建立索引。** 当前平铺一千条会话，仅查标题就要比较 500,500 次路径。把排序和索引从绘制挪到快照采用时，保留现有拖排、来源和点击规则。
3. **清理旧侧栏和旧统计入口。** 旧 Bot 轨道与常驻 FPS 共 432 行已脱离编译。F12 仍枚举九个旧轨道灯位。原生运行统计只消费唤醒信号，上游仍在复制整份运行数据。

## 已核实的遗留项

按编译入口与符号引用交叉核对，下表列出两个脱离编译的 Rust 文件、八个在仓内源码中仅出现定义的 TypeScript 函数，以及测试专用包装和多余参数。建议先清理独立文件和无调用的包装，再处理界面和协议接线。

| 位置 | 依据和处理建议 |
| --- | --- |
| `native/gpui/src/sidebar/rail.rs`、`glass_window/present_rate.rs` | 355 行旧 Bot 轨道、77 行旧终端 FPS，均无模块入口。前者还引用了 `sidebar/bots.rs` 已移除的 `BOTS` 和 `BOT_COUNT`。可清理两份文件；保留当前 `history_rail.rs`、`PREVIEW_ROUTE` 和 `PION_FRAME_PROFILE`。这项只减维护量。 |
| `native/raytrace/src/appearance.rs:6`、`native/gpui/src/glass_window/graphics_settings.rs:217–224` | 选择器直接遍历 `UI_TARGETS`。100–103、200–202、250、400 对应旧侧栏点、连线、尾线、底环。建议只过滤可选项，仍传原始索引。`system/ui_preferences.rs:380,424` 依赖同一登记表读写旧偏好；保留实例、未知键和显式媒体使用的 3002。 |
| `src/host/native/conversation/tool-summary.ts:81–85`、`display-payload.ts:76,204` | `historySummaries` 只有 `attachHistoryToolSummaries` 能写，仓内未找到调用。可撤掉整页 WeakMap 与空查找分支。保留 `history-reader.ts:481,582` 的逐行摘要、`history-encoding.ts:38,69` 的输出和独立实时摘要。回归覆盖首屏、工具详情、隐私省略与实时事件。 |
| `src/host/native/business/sessions.ts:55–63,223–225`、`session-rewind.ts:14–19,143` | `fileResults`、`settledCommits` 还在登记；各自查询函数 `retireNativeSessionFileResult`、`isSettledNativeRewindCommit` 没有调用方。可去掉两组标记和查询。保留 `ports.source.record`、`displayCurrent`、原 ticket、`registry.ts:166–172` 的迟到回执处理。 |
| `src/host/native/conversation/history-transfer.ts:122`、`src/shared/conversation-timing.ts:11` | `historyTransferPrefix`、`mergeTurnTiming` 仅见定义。实际前缀比较走 `history-reader.ts:387` 的 `batchHistory(scanHistoryPrefix(...))`；真实时钟解析仍在用。 |
| `src/shared/desktop-protocol/native-project-picker.ts:5,18`、`native-display-settings.ts:15` | `parseProjectMutation`、`parseProjectSelection`、`parseNativeDisplayFavoriteSetParams` 仅见定义。`agent.ts:249–258` 已向 `validate*` 传入解析值。可逐个去掉外层包装；其他仍有原始 JSON 调用者的入口另核。 |
| `src/main/agent/stop-for-history.ts:13`、`tests/unit/sessions/stop-for-history.test.ts:59–61` | 仅测试引用此转发函数，参数化测试两路最终都调 `stopWithProcessExit(client, true)`。可合并等价分支，保留有界等待与 `agent-bridge.ts:4259` 使用的真实 `stopWithProcessExitBarrier` 两种语义。同步 `docs/development.md` 的路径。 |
| `native/gpui/src/business_wire.rs:35`、`sidebar/pending_view.rs:36` | `PanelReadQueue::settled(_ok)` 只对比代际，6 个文件的 16 处 `self.reads.settled(...)` 仍传成功标志。`set_pending_rows` 也忽略 `_verified`。可移除无效实参；各面板处理成功与失败、待处理跳转核验继续独立。 |

### 需要先核对用途

- **菜单可见性**：`glass_window/root_render.rs:223–229` 计算 `menu_blocked`，`sidebar/session_menu.rs:236` 却接成 `_blocked`；`row_menu_allowed` 另查焦点、窗口、拖动等条件。先验证项目选择、媒体层、跳转和归档页的预期互斥，再决定统一判断或移除多余参数。仅凭参数名无法断言实窗有穿透。
- **旧外部接口**：`agent-bridge.ts` 的 `getToolPermissionExtensionPath`、`openModelProviderAuthUrl`、`getSessionForkMessages`、`getThinkingLevels`、`listBranches` 未见仓内调用。核对外部消费者后可精简。`getRunCheckpoint`、`discardRunRecovery`、`restoreRecoveredCheckpoint` 涉及恢复功能，应先对照迁移清单，区分待接入口和已退役入口。
- **旧侧栏 Token 读取**：`src/main/agent/session-token-total.ts:133–151,337` 的 `readSessionTokenTotal` 与 `readSessionTokenSnapshot` 仅见测试使用。生产目录走 `session-discovery.ts:162–190`。先把仍有价值的用例迁到当前入口；`usage-ledger.ts` 依赖 `readSessionUsageSnapshot`，完整账本读取另留。
- **依赖与旧文件名**：本次未找到有充分依据直接移除的整包依赖。`src/main/terminal-service.ts:55` 按需加载 `node-pty`；`esbuild` 和 `yaml` 仍供进程及工作流测试使用。`patches/pi-coding-agent-1.4.0-node-executable.patch` 是 SDK 补丁回归夹具，`scripts/apply-sdk-patches.mjs:9–10` 说明了多个版本共用 RPC 实现的原因。旧 `src/renderer/`、`src/preload/` 已退出当前工作树，`scripts/native-dev-runtime.mjs:90` 仍用路径识别意外引入的旧入口。
- **图形库兼容面**：`native/raytrace/src/renderer.rs:751–825` 存在多代布局入口。`set_depth_layout_glass` 无仓内调用；`set_oneiron_layout_glass*` 多用于离屏夹具。主窗口用 `set_posed_layout_glass`。先收窄未用包装，保留实测裁剪、姿态和现有测试；`chat_glass.rs:453` 仍有圆盘测试。
- **测试与文档**：`tests/unit/agent/subagents-bridge.test.ts:62,102,133` 仍模拟旧的两段打开流程；`agent-bridge.ts:5843` 已走 `resolveListedSessionSource` 与 `captureSessionBranch`。当前 `src/host/native/business/tasks.ts:90–105` 走 `history.read` 和本地显示快照。优先覆盖这条路径，再确定是否需要维护旧 Bridge 夹具。旧 512 条回执预期单独对照 `docs/native-tool-receipt-lifecycle.md`，保留计费去重与跨运行案例。

## 可复用与性能热点

以下是静态调用关系和复杂度，耗时、帧率及内存收益待测。

| 优先级 | 位置与开销 | 建议及验收重点 |
| --- | --- | --- |
| 高 | `glass_window/root_render.rs:196` → `backend_workspace.rs:1207–1225` → `backend_chat.rs:403`。有待处理分组时，每次投影重新收集全部 `(cwd, path) → (route, title)` 到 BTreeMap；`sidebar/pending_view.rs:38–50` 还按 token 或行重复遍历。 | 用路径索引指向当前行，读取当次标题。`backend_chat.rs:2256–2259` 的路由修订忽略纯改名，单靠它缓存标题会显示旧名。待处理数据变动时一次生成 token 与标记索引。保留 route 优先、缺 route 才按路径匹配、同路径换实例及请求代际。对比无请求与一条请求的长列表重绘。 |
| 高 | `native/gpui/src/workbench/sessions.rs:147–173,981–988`。每展开一个文件夹重扫全部成员，每个可见项又从头按路径或 ID 找行。`session_drag.rs:78–90` 校验兄弟项时重复查找。 | 复用 `sidebar/tree.rs:762` 附近按父级分组、稳定排序的做法；快照内存源下标，操作仍传真实身份。`sessions/archive.rs:7–10,41` 已只布局可见行，可按快照和查询复用过滤结果。核同级同序、折叠、搜索、拖排及迟到恢复。 |
| 高 | `src/main/run-store.ts:289–300,361` 一次普通 `update` 包括修改副本、保存副本、通知快照和返回副本，共四次 `structuredClone`。`agent-bridge.ts:1397` 暂存完整运行数据 160 ms，`src/host/agent-service.ts:293–298` 只取唤醒后重新读 `activeNativeMetrics()`。 | 原生订阅改用变更通知，沿用合并周期；无完整订阅者时省通知副本。结果未用的内部更新可另省返回副本。保留可变对象隔离、完整任务详情和真实用量。比较长输入、多工具轮次的复制次数和事件循环延迟。 |
| 高 | `native/raytrace/src/renderer_transcript.rs:248,356–397` 多次调用 `layered_seats()`；`renderer_layered.rs:49,63–101` 为判断是否为空也建数组、检查两两重叠，重叠时继续排序去重。`renderer.rs:980` 编码前再次计算。 | 在同一帧几何与灯确定后共享分层计划，先区分有无重叠再按需生成层序。保留 sidebar 强制分层、精确深度位值、灯面、裁剪和各源独立准入。先计规划次数与 CPU 耗时，再用离屏画面对照；避免跨帧缓存失效问题。 |
| 中 | `backend_interactions/queue_drawer.rs:56–60` 每行遍历 token，再从头扫 `controls.actions` 查移除动作；长队列最坏二次增长。 | `backend_interactions.rs:1212,1432` 已按 token 收集按钮，同时登记 Remove 资格。列表直接查表，继续以 revision、token 和真实 runId 拖排；保留多行正文自然高度。 |
| 中 | `backend_models.rs:293,1021–1031` 生成每个模型标签都线性查提供商；`backend_interactions/command_drawer.rs:84,192` 查询时反复转小写。 | 页合并后生成提供商索引与搜索文本，沿用 `settings/models/model_cards.rs:16,68` 的按快照复用方式。保持精确模型身份、分词匹配和 `PickerCopy` 已有失效规则。 |
| 中 | `src/host/native/conversation/project-catalog.ts:82–116` 多次等待首个就绪源时，同一长期未完成的 `next()` 可重复参加 `Promise.race`。 | 用一个迟迟未返回的源和持续就绪的其他源验证等待回调是否增长。若复现，沿现有 `ready` 队列只唤醒一次等待者，保每源一次 `next()`、公平分页及 `return()` 收尾。 |
| 中 | `src/host/native/business/plugins.ts:148–164` 同快照连续分页时每页重新过滤完整目录并拼搜索串。 | 参考 `business/models.ts:111–139`，按目录、已安装快照、查询和类别复用最近一组结果；空查询加全部类别直接切页，保持只读缓存与主动联网分离。 |

另有三处小范围复用：

- `backend_workspace/catalog_navigation.rs:296–304` 与 `workbench_navigation.rs:312–320` 的九步显示清理可共用一个方法。未读票据、草稿目录退休、恢复状态和跨项目处理继续由各入口决定。
- `native/gpui/src` 有 40 个文件出现 JavaScript 安全整数上界，优先复用 `agent_wire.rs:7` 的常量；区分允许 0、正数、预留下一修订的 `<`，以及用于估算编码长度的占位值。
- `src/host/native/conversation/` 的 `history-reader`、`history-file-changes`、`history-user-images`、`history-tool-images` 和 `tool-summary` 共享同样的非空、非数组对象判断。只抽这个谓词；图片、私有字段、来源和各域字段规则保持独立。

## 按职责拆分

先迁纯函数和内嵌测试，再移业务方法。Rust 优先在现有子模块中为原类型增加 `impl`，TypeScript 沿现有目录传窄接口。每次只移动一组职责，保留原状态持有者。

| 文件（含测试行） | 优先拆出的部分 | 继续放在一起 |
| --- | --- | --- |
| `src/main/agent/agent-bridge.ts` 7,828 | 先把 `trackNestedToolUsage`、`trackBackendEvent`（2240 起）按运行记录归组；再拆 `dispatchNextLocalFollowUp` 至队列操作（3031–3444）、提供商认证（6609 起）。已有 `agent-bridge/` 和 `queue-projection.ts` 可接。 | 后端池、当前选择、实际在途请求、结算与队列派发时序。 |
| `src/host/agent-service.ts` 1,306 | 先拆 531 起的 Git 工作树装配和 562 起的会话效果装配，再按 `business`、`conversation`、`media` 分出 922 起的请求处理。 | 连接、选择、文本回执消费、关闭顺序与剪贴板 ACK 特例。 |
| `src/host/native/conversation/history-reader.ts` 921 | `projectRange`、`contextTools` 等装页逻辑与 `readSnapshot` 的显式只读文件适配分开；沿用已有编码和分批模块。 | SDK 快照身份、缓存、选择与末块写出后才采用的基线。 |
| `src/host/native/conversation/conversation.ts` 618 | `createNativeConversationService` 从 78 行延伸到文件末。先拆 `send` 内的斜杠命令分派（270 起）、媒体及引用准备，再分 `start` 与 `resume` 的结果处理。 | 选择代际、真实在途集合、信任、媒体转交和实际派发时机。 |
| `src/host/native/business/git-source.ts` 780 | 文件与仓库取样（169–345）、冲突读写（346–565）、普通变更和工作树操作分开。 | 同一写入队列、Git 实例、真实文件句柄及关闭收尾。 |
| `native/gpui/src/chat_view.rs` 3,937 | `HistoryViewport` 与阅读手势（445–1000）、正文发布与定位（1297–1779）、状态抽屉和内容绘制。`chat_view/measurements.rs` 可再拆阅读定位求解（982 起）。 | 视口、手动阅读锚点和当帧重排补偿；不复制消息列表。 |
| `backend_chat.rs` 3,127 | 选择登记（734 起）、历史读取计划（1063 起）、历史回执（1635 起）、目录行采用（2201 起）。把纯解析先移进 `backend_chat/`。 | `handle_owner_event` 统一分发，真实票据、选择修订与迟到处理单一持有。 |
| `backend_chat/history_live.rs` 1,740 | 先拆 `PageEvidence::read` 和 `merge`（1277、1337），再分历史回执、实时增量和工具组发布。 | `HistoryLive` 持有显示修订、真实 render key 与页间身份，保持实时内容优先规则。 |
| `backend_workspace.rs` 1,400 | `command` 和 `finish_command`（488、562）、认证操作与投影（794、1286）、待处理跳转及侧栏投影（1121、1154）。后者可配合路径索引优化。 | `Workspace` 继续持有选择、连接、草稿和关闭顺序；复用已有 `owner_pump`。 |
| `composer_view.rs` 2,770 | `MainView` 的媒体与草稿交接（1566 起）、状态抽屉操作（2065 起）、`ComposerSlide` 布局（2697 起）。 | 常驻编辑 Entity、IME、焦点、停驻稿与原输入意图。 |
| `glass_window.rs` 2,373 | 设置和上下文导航（529、722 起）、键盘路由（1155 起）、`run_with_preferences` 中窗口装配与事件订阅（1408 起）。沿用 `glass_window/startup.rs` 等现有分工。 | `RootView`、宿主帧时钟、首帧确认与关闭链。 |
| `backend_models.rs` 2,520；`backend_drafts.rs` 1,836 | 前者先分 `Model/Provider/Page` 解析与 `Display`，后者分 journal 解码及撤销草稿交接。先移出各自尾部测试。 | 模型单写槽与最新选择；草稿来源、修订和实际提交。 |
| `workbench/sessions.rs` 1,528；`workbench/tasks.rs` 1,326 | 会话拆快照索引、分叉回执与整理树；任务沿 `tasks/dock.rs`、`editor.rs` 再分历史列表、详情和子会话投影。 | 真实作用域、写入与历史只读的区别、在途请求。 |
| `native/raytrace/src/renderer.rs` 1,901 | 背景源更新（570 起）、实测布局提交（718 起）、分层计划。 | 同一设备、帧资源和 `render_target` 的提交顺序。 |
| `native/gpui-wgpu/src/wgpu_renderer.rs` 4,072 | 固定来源补丁优先只整理本地新增的重放、字形与绑定相关代码。先分离 3253 起的离屏测试，再评估改动成本。 | 上游通用管线、surface 和设备恢复逻辑尽量少动，便于跟进上游。 |
| `scripts/native-package.mjs` 449 | 如继续扩展，可把 SDK／构件校验和二进制目标判别（182–278）与实际准备流程分离。 | 现有命令、导出路径和候选文件发布顺序；优先级低。 |

表中省略父目录的 Rust 路径均从 `native/gpui/src/` 起。仅迁出 `backend_models.rs:1250`、`chat_view.rs:3079`、`backend_chat.rs:2390`、`backend_drafts.rs:1056`、`sidebar/session_list.rs:488`、`system/ui_preferences.rs:438` 开始的测试模块，就能让六个主文件合计缩短 5,340 行，总代码量基本不变。拆前核对 `include_str!`：GPUI、raytrace 源码中有 31 处直接引用 `.rs` 文本。优先保行为和调用顺序断言，避免移动代码时只改字符串匹配求通过。

## 检查范围

- 按 `git ls-files -co --exclude-standard` 取当前工作树，覆盖 `src/`、`scripts/`、`tests/`、根启动与配置源码及原生应用、UI、渲染与平台适配。共 1,038 份 `.ts/.mts/.mjs/.js/.cjs/.sh/.py/.rs/.wgsl` 文件，约 29 万行，含测试。另查入口、依赖清单及工作流。排除 `art/`、`native/licenses/`、固定来源 `native/naga/` 内部实现、依赖与构建输出。
- 从 `scripts/native-dev-runtime.mjs:67–75` 六个入口静态遍历本地导入、再导出和字面量动态导入，含类型边。`src/` 的 256 个 `.ts/.mjs` 模块中 254 个可达；另有打包使用的 `sdk-catalog-pins.mjs` 和上述测试专用转发。Rust 按 Cargo 入口、`mod`、`#[path]`、`include!` 与着色器引用并入测试及示例，`native/` 审查范围内 411 个 `.rs` 中 409 个可达，23 个 WGSL 均有引用。另有 4 个 `.rs` 属于 `tests/fixtures/` 里的早期探针，单列为测试资料。
- 全仓做结构、引用、重复片段和规模筛查，重点路径逐段复核。条件编译、动态接口与外部消费者仍需单独核对。没有全仓重跑测试、启动实际业务窗口或采集性能数据。旧偏好、作者素材、离屏夹具、手动 CLI 与历史记录按原用途保留。
