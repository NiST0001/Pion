# P3 真实历史 GUI 进展

> 本文保留阶段历史与当时证据。P3 已按冻结范围完成，最新 G3 三门签收及移交项见[最终记录](gpui-p3-g3-acceptance.md)。

## 当前源码

- `native/gpui/src/shell.rs`：默认 `readonly` 工作区，由只读视图拥有会话侧栏；正常界面隐藏六页切换、调色及诊断占位侧栏。显式 `draft/content/controls/terminal/chat` 保留开发入口。
- `history_browser.rs`：共享历史页协议，每次最多 80 个物理条目；用户触边分页步进 40，重叠替换窗口。索引定位使用真实 `entryId/entryIndex`；自动分页须保留实际测得的 SDK 锚点，整页验证后才提交，失败保旧正文。来源修订、连接及选择代际拒绝迟到发布。
- `history_index.rs`：索引匹配已接纳页的来源修订、物理总数及 leaf；只接收真实用户消息时钟。SDK 条目 ID、节点时钟和来源身份均沿原记录，局部显示代际独立。
- `history_pane.rs`：每个会话常驻独立 Entity，正文、滚动句柄与阅读锚点仅存本进程内存；每 pane 最多缓存 160 个行 Entity。正常界面使用紧凑导航，旧分组和翻页条留在开发模式。行实体上限与正文/AST 管道字节预算分别约束。
- `history_navigator.rs`：32 px 紧凑索引带，按完整已接纳索引的真实用户 ID 展示邻近最多 9 个标记及前后用户箭头；导航事件仅表达定位意图，成功定位沿正文实测结果确认。
- `read_only_view.rs`：按真实 cwd/path/header ID 保存 pane；全视图同时仅准入一个历史 page/index 请求。普通工作区首帧由宿主单次启动已显式配置的本机只读 sidecar，所属 Ready 触发一次 status/list，默认选择首个会话，点击会话行直接读取。正常界面隐藏 raw 身份、手动刷新及关闭控件。切换或隐藏退休显示意图，真实 pending 等所属响应或 owner 实际 Closed 收口；构造、激活与状态读取保持纯元数据；启动仅由宿主首帧 hook 发起。

历史只恢复显示；工具、权限、任务、用量重放、认证、模型和真实派发保持关闭。阅读位置尚无跨重启持久化。

## 工作区收敛（本机定向通过）

本轮已完成默认工作区与开发实验布局分离、明确连接后的自动读取、重叠滚动分页及紧凑导航。离线构建/定向回归、真实只读管道与本机手动验收分层记录于下；此前 66 项回归及 GUI 收据仍限定在原版本与场景。

- **工作区与连接**：默认进入只读工作区，移除正常界面的诊断装饰与样本导航；显式开发 fixture 保留访问。仍须完整显式路径及用户明确点击连接；所属 Ready 仅消费一次连接读取意图，发出 status/list，列表首次成功后选首会话并加载正文。构造无 autoConnect，渲染无隐式读取；元数据错误保留重试入口，正常成功状态隐藏手动刷新/关闭及 raw 身份。
- **触边分页**：初始物理窗口最多 80 项；只有明确的 wheel/key/touch 用户输入在对应边缘触发前后 40 项步进的重叠页，布局变化与被动滚动通知仅更新位置。请求在途的惯性继续更新实测阅读锚点，提交前再次采样；新页包含该真实 SDK entry 锚点且来源/整页校验成功才替换，失败保旧窗。单 pending、退休仅停发布、真实回复/Closed 才收口的门保留。
- **紧凑导航**：正常模式固定 32 px 索引带，真实用户 ID 映射邻近最多 9 个标记；前后箭头逐条移动用户消息，位置未知时明确选择首条/末条。旧每组 12 项标记及显式翻页条仅在开发模式显示。
- **缓存与补读**：常驻 pane、160 行 Entity 上限、连接 epoch、选择代际及来源修订门保持。返回已缓存会话时保正文与阅读状态；若仅缺索引则只补 index，沿用正文页，避免重新请求 latest。
- **阶段边界**：用户对明确连接后的自动加载、会话切换、触边分页及紧凑导航回复“正常”，本隔离实例正常退出。复杂手势/布局、失败恢复和跨重启阅读继续待验。G3 原项目/worktree、附件、执行界面与真实发送仍待推进，认证、模型、派发及历史工具/权限/任务/用量重放继续关闭。

### 本轮验证

- 持久缓存离线 bins 构建无 warning，普通 lib/bins 79 项通过、2 个显式真实进程测试保持 ignored；本轮未改 Node 代码，未重跑此前 Node/types。首次构建因 ScrollEvent listener 类型推断失败，补显式类型后通过，原日志保留。
- 真实 `p3-history-probe` 通过既有页/索引/跳转/退休回复及新增 ScrollOlder/ScrollNewer：240 条手写 synthetic 条目、80 窗口、40 步进，实际 SDK ID 锚点与 render key 保持，空 final 保留；源/auth bytes 原样、profile marker 缺失、实际 CloseReceipt pending=0 后才清专有根。它独立于 GUI 几何证据。
- GUI `gui-egre4ruy` 用户反馈“正常”；默认工作区隐藏实验页与调试工具，连接后自动读取列表并选会话，真实用户编号导航及滚动触边交互按本轮指引验收。Wayland scale=1、RTX5090/Vulkan、software=false、1714×1382、615.78.08；无截图/剪贴板操作。
- `postcheck.json`：exitCode=0、外层 stdout/stderr EOF/join、fixture hash 与 SDK 文件集合保持、marker 缺失；GUI 主入口业务屏障成功返回，该实例已退出。
- 日志：持久 cache 的 `rust/logs/workspace-{build,build-final,test}.log`；`node/logs/workspace-probe-result.json` 指向实际探针日志；`node/cases/gui-egre4ruy/{stderr.log,postcheck.json}`。
- 本轮多个子代理调用曾中断，保留已落源码后按原分工续做；只读复核发现的暂存回复吞掉新跳转已改为可随时排空的显示槽并补回归。接口/编译、纯策略、真实 SDK/FS/管道和用户几何反馈各自限定范围，G3 保持未签收。

## 本机后端随窗口启动（本机定向通过）

- 普通界面移除“连接”按钮；正常工作区首个真实帧调用幂等启动 hook。完整隔离 Node/entry/profile/SDK/runtime 参数才可创建本机私有子进程；缺配置仅显示“未配置本地后端”，失败或退休后无自动重启/切根。开发 fixture 保持手动“启动本地后端”入口。
- 构造/set_active/状态读取均无启动动作；Ready 意图继续绑定真实 epoch、可见代际并单次消费，随后自动读取列表/正文。SDK client、认证、模型、真实发送及 PTY 保持关闭。
- child 已 spawn、等待 Ready 时退休：仅 hello/accept/shutdown 控制帧可继续写，普通请求仍拒绝或跳过；严格只读 Ready 后才 shutdown，再核 stopped、正常 child exit、完整 stdout/stderr EOF 和全部 I/O join。未知挂起仍持 guard，无 kill/超时放行。pre-spawn 退休仍返回原失败分类，未构造关闭正收据。
- 离线 bins 构建无 warning，普通 lib/bins 82 通过、2 ignored；另行执行5个故障进程用例全部通过，含 accept 已到、Ready 尚未发时关闭的文件门场景。hello/accept 尚待写时的提前退休仅有策略源码回归，未扩张为该阶段实进程验收。
- 真实 SDK 历史探针继续通过，源/auth 原字节及实际 CloseReceipt 保持。普通窗口 `gui-f0j5rv62` 用户确认无操作自动加载、无连接按钮，切换/滚动正常；退出0、外层 stdio EOF/join、fixture hash/SDK集合保持、marker缺失，实例已结束。
- 持久缓存日志：`rust/logs/autostart-{build,test,lifecycle-compile}.log`；`node/cases/autostart-4736dfec20b844308e45c80590bdaa5f/{lifecycle,history}.log`；`node/cases/gui-f0j5rv62/{stderr.log,postcheck.json}`。本轮无依赖下载/安装/截图/剪贴板/模型请求，未重跑 Node/types。

## 已取得证据

以下章节保留此前阶段记录；其中“本轮”沿各记录产生时的上下文，验证结论与收据范围保持原样，未扩展至上述工作区收敛源码。

以下为此前对话与验证记录，本轮仅阅读源码、整理文档：

- 离线 Rust 普通回归 63 项、Node 回归 88 项通过，定向 types 退出码 0；真实 `HistoryBrowser → SDK` 只读管道 probe 通过。
- 额外 owner 两场景真实回归与 GUI 布局 namespace 回归通过；这些定向回归未复现旧 GUI close failure。
- 用户确认新历史 UI 显示实际两条 SDK 文件元数据，并打开长正文；随后截图显示多行摘要按钮重叠，现已修正源码：摘要折叠空白/控制字符并有界省略，按钮固定宽高且裁剪，计数及分组控件与标记视口分行；标记视口有独立横向滚动条，索引带保固定布局预算。修复后已重新构建并完成下述本机 GUI 定向复测。

### 各 GUI 记录的范围

| 历史定位标记 | 已知结果 | 保留边界 |
| --- | --- | --- |
| `6MK` | 旧 GUI 根 mount/preexec 退出码 1 | 无业务正常关闭凭据 |
| `GGPaWx27` | 用户明确仅测试旧合成 A/B；退出码 1 | 业务 close 尚未确认 |
| `5wn_60ak` | 实际历史已加载，用户发现摘要重叠 | 分页、切换阅读及正常退出尚未验收 |

`/tmp/pion-gpui-p2.wdZF0c` 与 Node 临时根现已消失；旧日志路径仅供历史定位，原文件本轮无法重读。当前无这些旧 PID；旧 GUI 最终收口仍缺凭据，窗口存活与 clean 状态均未获确认。

## 下一步与退出门

- 本轮用户确认摘要单行无重叠、横向滚动、分组切换、索引跳转及 A→B→A 阅读保持正常，并正常退出；此结论限该隔离合成文件及当前本机窗口。
- 开发期手动连接/刷新、显式翻页/分组与合成页属于验收入口。后续收敛到原产品的会话、自动加载/滚动分页及历史导航交互，调试入口与业务界面分开，产品范围沿原计划。
- 继续验证复杂布局/手势/错误恢复、跨重启阅读持久化、项目/worktree、附件和最小执行安全交互；真实派发保持关闭。
- G3 保持进行中；已有 probe、离线回归和局部 GUI 确认仅覆盖各自场景。
- 用户已明确批准在 `$HOME/.cache/pion/gpui-migration` 恢复 Cargo.lock 锁定依赖，并继续离线验证及隔离 GUI。沿已安装 Rust 1.98.1，系统软件、SDK、配置与凭据保持原样；无截图、剪贴板及模型操作。首次全目标 fetch 遭工具时限中断，确认旧下载进程已结束后，继续同源 Linux 目标的锁定依赖恢复。Linux 目标锁定 fetch 随后退出 0；离线 bins 构建无 warning，lib/bins 普通回归 66 通过、2 个显式真实进程用例保持 ignored。本轮未重跑此前 Node 88 项与 types，Node 仅重新离线打包 sidecar。

### 持久缓存本轮收据

- 缓存：`$HOME/.cache/pion/gpui-migration/`；ignored `native/gpui/dev-runtime.local.json` 已指向此 Rust cache/target，沿已装工具链。
- 构建/回归：`rust/logs/restore-{fetch-linux,build,test}.log` 与 `restore-watch.json`；GPUI 0.3.10 的单行/ellipsis API 和 gpui-base 0.8.1 水平滚动条已核源码并编译通过。
- GUI：`node/cases/gui-b43ckk60/`；实际 Wayland、scale=1、NVIDIA RTX 5090/Vulkan、software=false，1714×1382，驱动 615.78.08；沿现有系统字体，未恢复旧临时 emoji 字库，未截图/操作剪贴板。
- 用户直接回复“全部正常”；`postcheck.json` 为 exitCode=0、外层 stdout/stderr EOF/join、fixture hash 与 SDK 文件集合原样、profile marker 缺失，GUI 主入口真实业务退出屏障成功返回；该实例进程已退出。上述收据独立于旧 GUI 未知退出，未补造旧凭据。
- 新 helper 回归覆盖多行/控制字符折叠、长 Unicode 截断及空摘要。构建/纯回归、用户手动反馈、实际退出/FS 收据分层；跨平台、完整 G3、provider/计费及发行继续待验。

既有协议与阶段证据见 [功能约束](../../feature-contracts.md)、[只读管道记录](gpui-p3-readonly-pipe.md)及[迁移计划](../migration/gpui-migration-plan.md)。
