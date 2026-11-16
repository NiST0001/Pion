# P3 原生会话业务纵切（进行中）

本批补齐显式交互入口、会话执行意图、原生交互面板、消息身份与阅读存储。隔离 SDK/faux 进程已走通发送、流式、权限、提问、实际写入、历史/live 身份和中止；本机 GUI 已确认草稿切换、聊天交互及跨重启阅读，实例退出记录分层列于下。**P3 按冻结三门完成，G3 已签收**（[最终记录](gpui-p3-g3-acceptance.md)）。附件与精确身份队列新增源码已有离线及隔离 SDK/faux 进程证据，附件顺序与 Tab/队列取回已有本机分层定向 GUI 收据；后续图片预览、@ 文件快照引用、真实计时与未知/跨后台控制已接源码，源码阶段已由最新独立运行验收收口；完整矩阵、真实模型服务、认证及计费兼容性另行验收。

## 源码边界

- `native/gpui/src/main.rs` 仅在显式 `--interactive` 且业务 Node、entry、userData、SDK 根和 runtime 路径完整时选择交互 owner。私有管道的 full 业务能力与普通只读路径分别准入；默认 readonly 的八方法白名单保持原样，缺配置保持诊断模式，失败无自动重启或切根。
- `src/host/native-conversation.ts` 将 `conversation.select` 定义为纯选择意图，携 exact cwd、sessionPath/sessionId 与递增 selectionRevision；新会话先用明确 null/null，选择阶段无 SDK 分配。A→B→A 的旧回执持续退休。
- 显式 Send 才进入已有 AgentBridge 的启动/切换/新建及 prepare 通道。已有会话先经 no-follow 历史 header 预验；prepare 复用 Bridge 的真实后端准备与同步，避免通过投机 `session.state` 打开 SDK。发送前复核信任、backend/session 身份，强制 `yolo=false`，模式仅 build/plan，权限与能力继续沿原后端执行门。
- 核心斜杠命令在准备、入队及模型输入前由共享目录消费。发送/队列/abort 持所属实际 Promise；实际调用后的 accepted 事实独立于选择显示资格，派发错误保 unknown 与 backend 隔离。切换、取消或隐藏只退休相关意图，原 pending 持续至真实收口。
- `src/host/agent-service.ts` 在首次 scoped select 前保留既有外层 legacy mutation 接口；进入 scoped 会话通道后拒绝旁路会话变更，防止两条通道争夺后端。该兼容边界由 Node 服务执行。

## 原生视图与存储

- `conversation_pane.rs`、`interaction_panel.rs`、`workspace_conversation.rs` 接入常驻输入实体、build/plan、发送/队列/取消、信任/权限/提问交互。父 owner 持唯一传输和实际请求槽；面板只发意图，切换保所属草稿、卡片与回答状态。草稿切换、发送、权限/提问与停止已有本机隔离 faux GUI 反馈，完整 deny/计划/能力/队列及几何矩阵仍待扩展。
- 正文统一进入单个 `HistoryPane` 视口，沿 `live_projection.rs` / `chat_state.rs` 使用实际 SDK entryId、live message ID、backend/session 与来源代际归并；render key 独立，保空 final 权威、裁剪正文与退休结果规则。真实 STATE 与历史已通过隔离 SDK 进程对照；准备前旧 STATE 按较旧修订拒绝，最终 STATE 实际接纳。
- `native-reading-store.ts` 通过已有 profile writer 在显式 userData 下保存 `pion-native-reading.json`，按真实 cwd/sessionPath 分隔阅读 entry/偏移及末尾意图，支持跨重启恢复的源码通道。读取和写入串行；no-follow、文件 stamp、格式与预算检查失败保源，仅 ENOENT 初始化。
- 阅读写入复用原子 JSON 暂存/sync/close/rename；rename 前同步调用原 owner hook，提交成功后才更新缓存。发布后 owner 退休时丢弃旧缓存；未知文件收尾隔离并保真实 I/O 槽。同机同布局跨重启阅读已获用户确认；字体/宽度变化与复杂阅读几何继续待验。
- `native-workspace.ts` 新增 `project.list` / `project.worktrees`，复用既有 ProjectStore 与 Git NUL registry parser/runner。要求 exact worktree root，复核实际 Git 完成后的 owner，保 detached 身份；错误保旧列表。查询仅本地目录元数据，无 fetch、checkout 或 SDK 启动。

## 背压与实际关闭

`agent_client.rs` 的八槽事件队列改为有界阻塞发布，饱和压力沿 reader/管道传回，UI 取事件继续非阻塞。`wait_closed` 在等待时排空退休事件；`read_only_owner.rs` 在 guardian joined receipt 后补收有界尾部，确保确切回复退休原 pending ticket。

CloseReceipt 仍依赖真实 child exit、stdio/reader/writer join 与 guardian 完成。单独 ACK、队列清空和界面关闭仅提供各自事实；失败 Root、未知 pending 与 marker 保留，后续成功实例的收据只归该实例。

## 已有证据与本批验证限制

持久证据根：`$HOME/.cache/pion/gpui-migration/`。本文件整理仅阅读源码、既有日志及静态 diff，未执行构建、类型检查、测试或 GUI。

| 证据 | 已记录范围及限制 |
| --- | --- |
| `rust/logs/p3-business-build.log`、`p3-business-test.log` | 本批早期源码离线编译及 CPU 回归；日志快照仅覆盖其执行时源码。 |
| 本轮 full Rust 116 回归收据 | 发生在后续 receipt/backpressure 修改之前；保留为早期完整快照。最新定向 pass 只覆盖其明确范围，最新完整 Rust 回归仍待执行。 |
| `node/logs/p3-business-tests-final.log`、`p3-business-types-{node,test}-final.log` | Node 定向回归及 node/test 类型检查已有通过记录；后续修复的覆盖按各日志分别核对。 |
| `node/logs/p3-business-sidebar-{summary,vitest,typesnode,typestest}.log` | Bridge 次要会话列表失败保真实主同步结果的定向回归与类型检查；该修复后的真实业务进程尚待复验。 |
| `node/logs/p3-business-{process-first,process-diagnostic,patched-process}.log`、`p3-business-sdk-*.log` | 隔离真实 metadata、离线 patched SDK 与 faux runtime 装配/进程多次诊断；已有 preparation-failed、dispatch-unknown 等失败，尚缺完整业务成功收据。相关 tmp Root 保留。 |
| `node/logs/p3-backpressure-evidence.md`、`rust/logs/p3-backpressure-*.log` | 实进程定位八槽 try_send 饱和，修复后定向回归/离线构建已有通过记录。修复探针到达独立 STATE 投影失败，随后该实例 Closed / actualPending=false；此进展仅证明其传输与实际关闭。最终 owner 尾部排空追加后仍需完整进程复验。 |

上述表格保留各中间版本及失败诊断。后续用户已授权离线缓存 SDK 副本按仓库锁定补丁装配，以及本机隔离 faux GUI。原认证未挂载/读取/复制，项目依赖及已安装应用保持原样；无下载、登录、真实模型、截图或剪贴板操作。

### 完整进程与 GUI 后续收据

- `node/logs/p3-conversation-identity-final-{result,evidence}.json`：完整 Rust owner → 实际补丁 SDK/local faux 通过。history/live 同时核对真实用户和最终 assistant SDK ID；read/write 单次权限、真实提问与写入、流式、中止及两次最终 STATE 通过。CloseReceipt 覆盖诊断 wrapper，wrapper 另等内部 Node 实际 close(0) 并关闭日志 FD；owner Closed、actualPending=false，隔离 auth 原字节、原 Node/SDK hash 保持。普通消息 entry 收据由 runtime 验证 append 成功、原 SDK 对象及当前 branch 后发布私有显示 custom metadata；克隆 WeakMap 保 timing 与原对象关联，main 仅沿真实 client/runtime/snapshot scope 绑定。
- `node/tmp/p3-gui-khom22yt/`：用户反馈业务界面“全部正常”，实际 JSONL 含首轮工具/最终回复及第二轮 aborted；退出码1、stdio EOF/join，原输入/SDK/auth 保持、marker缺失。未计正常退出，也未重开该根。定位为阅读偏移小数被外层纯整数解析拒绝。
- 修复仅让 Agent envelope 的 `params.position.offset` 接受有限、有界带符号/小数；request ID、selectionRevision 和其他数字仍要求 canonical safe unsigned integer，默认握手解析保持原门。`node/logs/p3-reading-wire-tests-final.log` 的5文件52项及两套 types通过；首配置语法失败日志保留。真实 `p3-reading-wire-process-result.json` 同时记录旧 bundle 对合法小数退休/exit1、新 bundle SET/GET/实际落盘/stopped/exit0，均无 SDK 会话创建、auth变更或清锁。
- `node/tmp/p3-gui-9kf7tufx/postcheck.json`：新根复测用户反馈“正常，已退出”；exit0、stdio EOF/join、不可变输入/原 Node/SDK hash 保持、marker缺失。阅读记录为真实合成文件用户 entry `a-0096`、offset=-201、follow=false。
- 同根在上述正面退出后正常重开：用户反馈“位置恢复正常，已退出”；`reopen-postcheck.json` 为 exit0/EOF/join、SDK全部文件保持、marker缺失。其“整个阅读文件字节不变”断言为false，原日志保留：另一会话新增自己的显示记录。`reopen-reading-evidence.json` 将现存 A 记录单独序列化，SHA256 与重开前整份单记录文件一致，正面确认原 A 记录原样；未把全文件断言计通过。原会话/实体和当前会话记录分别归属。
- 两次新窗口为 Wayland scale1、RTX5090/Vulkan、1714×1382；未截图，证据限用户反馈与所属进程/FS记录。所有上述实例已结束。

## 附件与队列阶段证据（含定向 GUI）

### 源码与交互边界

- `src/host/native-attachments.ts` 的 `NativeAttachmentStore` 私有保存原字节及 metadata；no-follow、目录/FD 前后 stamp、完整字节/尺寸/预算逐项核验，UI 仅取得 opaque ID/名称/尺寸收据。原生文件选择、顺序文字 chip、删除确认已接源码，后续 PNG 私有快照预览源码边界见下节。
- `src/host/native-display-payload.ts` 在 `agent-pipe.ts` 的 Node→G1 出口剥 `image.data`，SDK JSONL、RunStore 与 provider 的原始图片数据保持。普通附件原字节沿原 SDK 输入，ComputerUse 图像门仍独立。
- `native-conversation.ts` 在 SDK startup 前校验附件 IDs 和文字/图片合并预算；logical→actual scope 仅在真实 invoke 前提交。所有明确 preinvoke 失败返回原 UI target、解除所属槽并保稿/图，提前分配路径无 scope 迁移；accepted 事实与显示退休分离。内部 abortState 仅读既有 `getNativeConversationState`，A→B→A exact existing target 可 Stop，无 prepare/SDK.open。
- `native-queue.ts` 与 Rust 队列面板复用原 SDK IPC/Bridge 的 `queue.remove/edit/send`；exact backendId/queueRevision/runId 及 cwd/session 守目标。retained 编辑结果允许旧 revision 原身份重取，未来 revision 拒绝；点击时 token/空草稿 fence 防迟到覆写。未知恢复及跨后台控制的后续源码边界见下节，完整矩阵继续待验。
- `NativeAttachmentStore` 未确认 FD close 时保原 handle 和 closePromise，拒新请求并持隔离/profile marker；禁止按数值 FD 重建、重试或用后续实例收据覆盖未知旧根。
- `references.list` 为受控 Git 文件名候选，Rust AgentMethod 已注册；后续 @ 菜单、文件快照与 PNG 预览源码已接，运行验收范围沿下节单独记录。

### 已读离线与独立进程收据

以下路径均相对 `$HOME/.cache/pion/gpui-migration/`。本次文档同步仅阅读既有日志/源码及静态 diff，未运行构建、测试、类型检查或 GUI。

| 证据 | 本批明确范围 |
| --- | --- |
| `rust/logs/p3-attachments-preflight-build.log`、`p3-attachments-preflight-test.log` | 已有离线 `build --bins` 完成记录；`test --lib --bins` 各目标合计145 passed、2 ignored，0 failed。仅覆盖该日志源码快照。 |
| `node/logs/p3-attachments-preflight-tests.log`、`p3-attachments-preflight-types-{node,test}.log` | Node 11文件323 passed；node/test types 由父级执行记录为通过，两个类型日志为空，无额外诊断内容。本次未重跑。 |
| `node/tmp/p3-attachments-queue-preflight/` | 新独立 bundle 缓存；与旧 GUI bundle 及原依赖隔离。 |
| `node/logs/p3-attachments-preflight-process.log`、`p3-attachments-preflight-process-result.json` | 新隔离进程 probe 完成，外层 exitCode=0；真实 SDK/faux root 与下行证据一一对应。 |
| `node/tmp/p3-attachments-final-f5ac40e0-8078-4cc5-8694-cb22a2daf3e8/` 的 `result.json`、`receipts.json`、`g1.json`、`provider-input.jsonl`、`run-store-snapshot.json`、`children.jsonl` | 两张含 metadata PNG 的原字节/顺序经 SDK JSONL、RunStore 与 faux provider 核对；G1 无 image.data/base64。exact queue.remove/edit、A→B→A retained旧revision取回、未来revision拒绝、abort settled后手动原文/附件重发及实际queue.send已有进程收据。 |

该新 root 的 `result.json` 为 failed=false：sidecar close(0)、stdout/stderr EOF、profile marker 缺失，原 SDK/补丁 SDK 文件集及隔离 auth hash 前后相同。SDK child 由原 owned stop 机制退出143，4条 stdio 均 destroyed；各自退出事实分别保留，SDK child 未记为零码。命名空间内 `/work/tmp/...` 与宿主 `node/tmp/...` 对应同一证据实例。

较早 scene4 在 RunStore debounce 发布前过早断言，实例已正常收尾；修正探针等待后的 scene5 通过，最新 preflight 新根收据列于上表。更早 scenario2 因回调断言而终止 namespace，缺实际关闭收据且 marker 保留；该失败根持续隔离，后续成功收据仅归各自新实例。旧 `p3-gui-9kf7tufx` 只保上一节已有聊天/阅读证据范围。

### 本机附件与 Tab/队列定向 GUI

- `node/tmp/p3-attachments-gui-yrks0xsc/`：首条两图的 SDK/faux 输入顺序为 1、0，与原移除后重加脚本一致；用户报告 Tab 仅切换按钮，该轮队列验收失败。实例正常 exit0、stdio EOF/join、immutable inputs/Node/原 SDK RPC hash 保持、marker 缺失；失败实例保留。
- 源码定位：GPUI 先派发键绑定 action，随后才到原 keydown capture。改用 `QueueDraft` typed action，限定 `PionConversationComposer > Input`；再次核实际焦点、有效草稿、IME/active，沿原 submit 权限/pending 门，空稿/其他控件及 Shift+Tab 保原导航。选图返回只在原 dialog intent/epoch/selection/正文 revision 有效时归焦点，迟到 Node 回执与隐藏/退休意图均不抢焦点。
- 修复后离线 `rust/logs/p3-tab-focus-build.log`、`p3-tab-focus-test.log`：build --bins 与 test --lib --bins 通过，147 passed、2 ignored。新增纯门控及实际 GPUI Keymap resolver 回归；完整窗口派发由后述 GUI 定向验证。
- 另获明确许可的新实例 `node/tmp/p3-attachments-gui-zl9o78jm/`：用户反馈“全部正常，已退出”。SDK 与 faux 的取回后图片原字节顺序均为 0、1，原流 persisted aborted，随后用户显式发送恢复正文/附件；exit0、stdio EOF/join、immutable inputs/Node/原 SDK RPC hash 保持、marker 缺失，相关进程均结束。
- 本轮第一条为用户主动纯文本，用户已明确确认。初始 `attachments-queue-evidence.json` 的首条 1、0 图序断言为 false，原文件保留；`attachments-queue-tab-evidence.json` 记录澄清及缩窄验收范围，tabQueueRecoveryPassed=true，未重标整份旧断言通过。两轮证据分层；第二轮仅覆盖 Tab、选图归焦点、队列取回图文、停止及显式发送。无截图、剪贴板操作、真实模型请求、原认证或联网。

图片预览、@ UI、未知恢复、完整输入/几何及跨后台复杂 case 继续待验；P3 保持进行中，G3 未签收。

## 后续并行源码阶段（历史 source-only 记录）

本节保留当时状态；后续获准运行及冻结 G3 签收见[最终记录](gpui-p3-g3-acceptance.md)。

本阶段仅修改源码/回归源码并静态审阅，**未执行构建、类型检查、测试、GUI、实际 SDK 或网络验证**。上节 147/323 等离线、隔离 faux 及两轮 GUI 收据保持原范围，均未用于证明本阶段实现通过；两个既有 GUI 已退出，无新增实例。P3/G3 继续进行中。

- `NativeTextReferenceStore` 私有持文件快照，prepare/release 只返回 metadata；`references.list` 菜单仅显式点击选择。`ReferencePanel` 按 scope、draft、UTF-16 触发范围受控 insert，拒迟到覆盖。`conversation.send` 接纳至多 32 个 UUID referenceIds，pre-SDK resolve 并核正文/引用/图片合并 24 MiB 预算，按 IDs 顺序拼接原 React `[文件参考 @name]` / `<reference-content>` 正文。prepare 保 metadata；显式 Send 后 SDK 用户文本沿有界显示投影经过 G1。
- `ImagePreview` 常驻 Root clip 外 Dialog。Node 仅读私有 snapshot，对 PNG 完整 CPU 解码并单次重编码为独立预览（≤512 px/边、96 KiB、无 metadata）；Rust 独立 CRC 校验及实际解码。JPEG 预览明确 unsupported，JPEG 发送保持原样支持；无 SDK/Photon 加载或新安装。
- G1 通用 text 为 64 KiB，字段合计 96 KiB、metadata 合计 192K；truncation receipt 在 Live/History 严校，裁剪显示保非权威。真实 preview method 成功 response 另有独立 ASCII 豁免，总预算 896K <1 MiB。
- 两个 Store 在 invoke 前同步迁移 scope；失败按精确 Entry 回滚。实际接受后 consume 原 IDs，选择退休保 accepted 事实。未知 FD 收尾继续持原 handle/Promise 与 profile 隔离。
- 用户时钟取 SDK 用户消息，轮末取所属 branch 真实 turn receipt，history/live 在同一 viewport 显示；无补造时钟、计费或队列控制。chrono 仅新增已锁定版本的直接依赖。
- Queue unknown 显式恢复核对原 initialTicket 链、原 backend/revision/run 与 fresh 空稿 token；真实 pending 持槽且无重复调用。跨真实 A/B 的现存后台精确 query/abort/queue controls API 源码已接，无 activate/open/ensure/spawn，完整矩阵尚未运行。

待验包括 JPEG 预览、图片双击编号引用、IME/菜单焦点与完整输入、草稿恢复、复杂安全/几何、跨后台及实际 SDK 矩阵；真实模型/认证仍另获授权。远程图片与通用资源加载器继续沿原计划验收。

## G3 固定退出清单（收敛冻结，已签收）

用户要求收敛，暂停新增功能。以下三项已按本轮明确执行授权取得最新证据：

- [x] **集成**：最新 Rust 构建、Node/test types 与改动相关定向回归通过；修本范围集成缺陷。
- [x] **主链路**：集中新根 faux SDK/GUI 验收聊天、停止、A/B 切换保稿、分页/基本阅读恢复、附件/队列、@ 文本引用、PNG 预览和时间显示；跨后台验基本控制，避免展开组合矩阵。
- [x] **安全收尾**：已有权限/deny/信任/计划门不退化，错身份、重复派发、丢稿/迟到覆盖及提前释放问题清零；实际进程/stdio/pending/marker 收据齐全，未知保隔离。

三项完成，按冻结范围签收 G3。构建、实际 SDK/faux、GUI、失败与重验收据分层列于[最终签收](gpui-p3-g3-acceptance.md)，历史记录继续保持各自源码快照范围。

### 移交后续，继续保留

JPEG 预览、图片双击编号引用、远程图片/通用资源加载、跨重启草稿持久化、扩展 Markdown/动效及复杂字体/分栏/浮层/异常/跨后台组合进入 P4 功能对齐或 P7 加固。既有功能契约保留，主链路数据/授权/身份/真实收尾问题仍挡 G3。真实模型及认证/费用兼容性单独授权验收；字体、许可与构件发行硬门保持。详见[冻结后的总计划](../migration/gpui-migration-plan.md#p3聊天会话与阅读纵切)。
