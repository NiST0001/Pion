# P4 固定收敛矩阵（源码盘点，G4 未签收）

> 当前 main 同步与 narrow 修复已完成源码和非 GUI 集中验证收敛，合并尚未提交。当前 full/types/Rust/Node 构件及限定实际收据见[工作台当前证据](../history/gpui-p4-business-workbench.md#同步后当前源码与非-gui-集中收敛)，旧构件/GUI 及 raw 失败保各自快照。按用户最新决定，P4 实现任务 #5 已完成，G4 留待后续 UI 迭代逐域验收；[同步记录](../history/gpui-main-sync-review.md#9-同步后集中验证与源码收敛)保取舍与验证分层。

P5 浏览器退出、原生商店与外链已交付实现，尚未执行新 types/测试/构建/GUI；本页既有通过计数及构件仅覆盖 P4 冻结快照，详见 [P5 记录](../history/gpui-p5-native-store.md)。

## 口径

- **#86 范围变更**：Electron 与 GPUI 均退役独立 `/agents` 工作流；固定矩阵中的 Workflows 行与旧收据保留原范围，该域退出后续验收。普通子代理、任务历史及 `/verify` 保留，旧工作流数据原地保留。
- 原固定范围：八业务域、全局认证及既有 P3 承接项，依据 `feature-contracts.md` 与 `gpui-migration-plan.md`。P5 原生商店、P6 PTY/系统剪贴板、P7 复杂几何/发行门保持原阶段；SDK/auth/收费/真实 Git 与工作流试运行继续单独授权。
- 下列 `source-only` 标记记录原源码盘点状态；当前已增加统一离线和限定实际进程/GUI 证据，具体覆盖以[工作台证据表](../history/gpui-p4-business-workbench.md#当前集中证据与失败历史)为准，逐域完整签收仍待完成。
- 当前完整 coverage 为383 files/8142 tests 全通过，三套 types0、native MJS5 files/13 passed；Rust all-target build0/test0、311 passed/7 ignored，outer owner rc 未捕获。Node 原 compile 成功/builder scanner1、独立 postpublication qualification0 及测试辅助构件分开记账。旧76/1461、Rust305/7、v15b publication/fullDeps seal 与 v7–v19 收据保历史快照；精确路径集中见工作台。本文仅静态 read/diff，无新 types/build/tests/GUI/SDK。
- 剩余范围保留在独立 G4 验收任务；用户已决定先完结 P4 实现，后续随 UI 迭代联合验收。接口、mock 和按钮存在仅记录源码事实。

## 中央接线

`agent-service.ts` 已注册 models/capabilities/tasks/git/workflows/sessions/usage/commands 八域。Rust `BusinessWorkbench` 常驻八页；全局 Auth Entity 独立。默认只读八方法持续拒绝业务入口。

中央已组合 command source/Composer 拦截、session effects、真实 ProjectStore/Git destination 准入、Git 写/工作树生命周期、显式 JPEG binary 与异步系统 URL helper，并纳入 retire/shutdown。构造、切页与 metadata 读取保持惰性；实际 SDK/认证/业务副作用由明确意图及独立执行许可准入。

共享门：strict schema、exact cwd/session、连接 owner、captured selection incarnation、真实 intent 高水位与实际 Promise。认证及 workflow 取消使用独立控制 lane；取消请求发出后，原 SDK/helper/worker Promise 继续持槽。连接退出等待 producer/Store/SDK exit/全部 stdio/FS/profile marker 正面收口。

## 逐域矩阵

### 1. Models / visibility / 子代理默认值 — `source-only`

- **源链**：`native-p4-models.ts` → Bridge existing model/thinking lease；原 visibility/subagent Store；Rust `p4_models.rs`。
- **门**：精确 provider/id/transport、backend/client/epoch/trust；credential-blind 冷目录仅取固定 SDK/hash metadata。完整私有目录按 owner/selection snapshot 每页两行遍历，Composer 共32 KiB，G1 无静默截断；runtime 动作守 capturedBackendId，冷态主模型应用 unavailable、无自动启动。Store 排队/load/precommit 核原 guard，rename 后保正面内存事实。
- **剩余签收**：忙态/后台/ABA、精确模型/思考等级、坏读/保存/迟到、数字默认值及重读；真实模型服务另获许可。

### 2. Capabilities / policy / questions / plan / YOLO — `source-only`

- **源链**：`native-p4-capabilities.ts` → 原 Store/Bridge；`p4_capabilities.rs` → Root 当前 plan receipt → 原 Composer。
- **门**：actual active backend/control、能力 epoch/信任、YOLO `confirmed:true`；external mutation 与 Send 共 lane；批准绑定 backendId，`plan.set/yolo.set` 必传 `expectedBackendId`。策略 partial/reset 沿 main 单队列发布，原子发布前复核原 owner/选择；FD3 收据跟踪实际执行收口供退出排空。
- **新增源码**：`pending_navigation.rs` → `read_only_view.rs` 的权限/提问快跳及蓝点使用 exact cwd/session scope，展开与选择沿原请求，无自动回答/授权。
- **限定已验**：`busy-fifo-02` 同 SDK busy 保存 `read:false` 保 desired新/applied旧；原 faux Promise causal release→settled→abort RPC 完成后，真实 capability applied receipt 先于自动 FIFO 一次，第二 provider 的 `getCurrentTools(transcript)` 无 read；Root/SDK/四 FD/profile/pending 已真实收口。原 driver 错断言/exit1/publication 保留，详见工作台 qualified 收据。
- **当前补充**：checkpoint/steer/listener 三例已核同进程 direct composition 的原 gate 实际 held、release 后 single FIFO 及所属 SDK/owner close；仅 local faux、非纯 G1/GUI，物理 provider 内部完成维持一般未知边界。
- **剩余签收**：完整 desired/available/applied 与 FIFO UI 矩阵、deny/风险/长期批准、自定义问题、跨会话 pending 快跳/蓝点及实际取消收口沿原 G4 范围，局部 case 未扩签 fullQueue/final G4。

### 3. Tasks / runs / 子会话 — `source-only`

- **源链**：`task-planning.ts` owned factory → `native-task-receipts.ts` → FD3 `nativeTasks.publish` → policy pipe cache → Bridge → `native-p4-tasks.ts` / `p4_tasks.rs`。历史沿 strict reader `taskDisplay` 单独显示。
- **门**：实际 factory、manager/entry/data 对象、完整 branch/header/runtime/client receipt；历史恢复/list/get 保 unknown，owned mutation 的实际 append 才提升。start/tree/compact 撤权，`null` 未知、`[]` 权威清空；属于私有软件边界。append 成功后投影失败只失权，保 SDK 成功结果；publish 仍等待真实 Promise。真实 append 抛错保原错误与先前显示，并隔离该实际 session 的后续写入，避免覆盖未知文件事实。
- **新增源码**：`child_session_view.rs` 常驻只读文字 Entity，`read_only_view.rs` → `ConversationPane.set_readonly_surface` 隐藏并阻断父控制准入，保父草稿/原 pending。
- **当前补充**：`p4-subagent-sourcebound-jvxkwfa8` 核 current main 最佳努力 starting/无 reservation 或 ACK、parent2/child6 faux callbacks、两个 child 实际 read/write bytes、exact root/run/source；startup model0，所属原 SDK143/四 FD/profile/root/outer 收口。prompt gen0→真实 agent_start gen1 被 fixture 误断言恒等，原 case false 保留；后续 stale/foreign 负例未执行。完整负例/TTL 实际过期/GUI inert/非零 usage 去重待原门。
- **历史限定已验**：`subagent-source-04` qualified 来源/收尾/会话快照见工作台；Root1/SDK1、内存 child2、faux requests4/费用0，原 factory/实际 parent/session/SDK append source 与真实 toolResult、children/detail、错 parent/backend/旧 revision 拒绝、选择退休保原 batch 已核。物理 user 第5行真实 entry/header 与 public SessionManager 一致；原 user entry_appended 观察 assert/driver false 保留（普通 message_end 持久化未发该事件，仅 custom metadata），未改原 case fullPass。原 nonce/inode 一次 graceful 后 Root0/stopped、SDK143/FD0–3 closed、profileAbsent、truepending[]。
- **剩余签收**：完整跨 bundle/伪造来源、分支/历史与 live 分层及 runs 窗口；TTL 仅核剩余期限、实际过期未验，GUI 父 inert/readonly surface、无派发/重复计费完整 UI 矩阵待验。旧 source04 子工具继承 read/bash 未实际执行编码工具；当前实际 read/write 正面见上述补充，无全工具禁写或非零费用去重实测结论；readonly surface 保原 pending/RPC 排空。

### 4. Git review / history / stage / unstage / commit — `source-only`

- **源链**：`native-p4-git.ts` / `native-p4-git-source.ts` → 原 GitService/scoped runner/CommandRunner；`p4_git.rs`。中央注入 trust、策略、Agent/Verification/Workflow idle，PTY 显式关闭。
- **门**：canonical/devino/registry/refs/index/dirty source；完整 review 单次消费；literal pathspec、有限 stdin；read 禁外部程序/lazy fetch。写沿真实 Bridge mutation lane 与 ToolPermissionStore 执行租约，未知 FD/child close 令原调用继续 pending，保持 Bridge/策略/profile 槽。
- **剩余签收**：过期/截断 review、命令 argv、stdin write/end、实际 child/stdio/FD close、已写后 review 失败事实、拒绝自动重放。真实 Git 写另获许可。

### 5. Discard / worktree 生命周期 — `source-only`

- **源链**：native Git source → `native-p4-worktree-source.ts` / `native-p4-worktree-helper.ts` → 原 branch helpers；Rust 明确确认入口。
- **门**：discard 普通单文件 no-follow/FD/identity、真实 unlink/close；工作树 root/目标/registry/merged/clean 含 ignored、会话及 worker 停止、SDK exit/全部 stdio、非 force remove/branch -d。删除事务仅凭当前 ALS lease 与私有 reserved-backend 集合豁免自身标记，真实 run/queue/control 仍检查。remove/branch 部分事实保留；unknown 持原请求和句柄。
- **新增源码**：`p4_git.rs` hunk/line selection → `native-p4-git.ts` → `native-p4-git-source.ts.applySelection` → 原 GitService；中央 `agent-service.ts` 已注入原服务及完整父级 guard/策略执行租约，FD unknown 保原调用。
- **剩余签收**：真实 helper argv 覆盖、缓存后台删除预留、exclude/目录/注册局部失败、独有 detached 提交、normal close/unknown 退出屏障；hunk/line 快照、跨页选择及实际 apply 后局部成功事实。

### 6. Verification / workflows — `source-only`

- **源链**：`native-p4-workflows.ts` → 原 Verification/WorkflowManager/runners；`p4_workflows.rs`。
- **门**：cwd/id/revision/信任/owner，实际 prepare/RPC/process/stdio，坏 Store 保源；start 与 cancel 固定独立 lane，取消保持原 start Promise。`workflow.cleanup` 与 receipt-only failed reviewer/tester rebuild 已由中央注入原 WorkflowManager/Core；cleanup 共用 Bridge mutation/策略执行租约，FD unknown 保原 Promise/资源占槽。
- **剩余签收**：长请求时取消真实可达、worker 正面收口、修复派发/清理 clean/唯一提交/失败记录完整矩阵；实际业务执行另获许可。

### 7. Sessions / private effects / 混合拖排 — `source-only`

- **源链**：`native-p4-sessions.ts` / `native-p4-session-source.ts` / `native-p4-session-effects.ts` → 原 Bridge/Store；`p4_sessions.rs` → Workspace/Root/Composer take→应用→ACK。
- **门**：组织 sibling revision/CAS、真实发现成员、private owner/select receipt；copy/fork/revert 取实际 SDK header/leaf、ledger 与原 writer exit 屏障。effect 保私有正文/原图至 ACK，原业务 context 保到 take，新选择 guard 发布；UTF8/JSON 预算在 adopt 前验，先 reserve fresh revision。rename 仅豁免自身实际 control Promise，invoke 前退休保持未派发，SDK 正面完成独立于 UI 投影。
- **新增源码**：`session_drag.rs` / `p4_sessions.rs` 使用真实 folder/session IDs、完整 sibling order/CAS、前后/中央归类/root 落点及保存占位；组织写复用原 Store。
- **剩余签收**：ABA/非空稿/IME/丢响应/局部成功/ACK 单次消费；混合拖排真实来源退休、同修订刷新、跨层落点与保存占位完整交互。

### 8. Session delete / migrate — `source-only`

- **源链**：native session source → Bridge scoped history/FS hooks → effects；`native-p4-destinations.ts` 由 ProjectStore membership 与实际 Git registry 给目标准入。
- **门**：实际 writer/stdio stop、header/cwd/FD stamp、先 ledger capture；迁移 wx 暂存→sync/close→link no-replace→自有 hardlink unlink 后核 ctime→held target FD 的 inode/nlink/完整 bytes/stamp→删源；未知保 journal/资源。删除只由 retained `new-draft` 授权 null/null；迁移采用 canonical destination cwd，下一明确 Send 才启 SDK。
- **剩余签收**：完整文件/偏好/ledger 故障矩阵、partial/late 成功、不同 cwd adoption、跨重启恢复与真正 close；真实 destructive 操作另获许可。

### 9. 全局 Auth / 系统 URL — `source-only`

- **源链**：canonical ProviderAuthService/UI → native auth source/controller → Root 独立 Auth Entity；中央注入 `native-system-url.ts` 的显式 executable。`CommandRunner` 白名单 env、单 URL argv、无 shell/输出捕获，核真实 child-and-stdio close receipt。
- **门**：target:null、原 operation/request/link 对象来源、opaque link IDs、秘密仅内存遮罩/专用提交。URL pre-dispatch 复核原请求，cancel 请求终止 helper 但等原 Promise；缺端口仍双端关闭 OAuth。OS helper 收口只代表委派完成。
- **剩余签收**：取消与 late link、helper spawn/error/EOF、状态投影、secret 过滤、登录/refresh/logout；真实认证及原源访问须独立许可，无复制/symlink/付费回退。

### 10. Commands / Composer — `source-only`

- **源链**：中央 commands domain/source → `executeNativeP4ComposerCommand` → Conversation Send hook；`p4_commands.rs` 与 Composer command result。
- **门**：在 generation/SDK/附件准备前消费核心命令；list/status/help 仅读，资源命令归 SDK；现存 client 的显式 prepare 与 exact header/branch/leaf/selection。compact own control、copy/export nativeGuard 守实际系统/文件边界；私有 export no-replace/unknown。Root 命令结果保草稿/图片/引用，无 SDK entry/计费身份。
- **剩余签收**：unsupported 列表、Tab/Send/参数换行、scope/忙态/退休、export 丢响应与实际文件收口；私有 clipboard 的实际系统写入及 ACK/关闭矩阵待验；compact/实际副作用另获许可。

### 11. Usage — `source-only`

- **源链**：原全局长期 ledger/collector/settings → `native-p4-usage.ts` / `p4_usage.rs`。
- **门**：全历史 lineage 去重后 UTC 年/月/日/月起点投影，coverage 全局、SDK estimate 标签；项目/模型/日完整分布仅 UI 分页，无账本裁剪。`usageBillingStartDay` 默认1、范围1–31，原 atomic queue/guard/precommit 与坏读保源共路；interactive 按保存设置默认后台开启，只读八方法组合不扫描。坏账本/未知锁/真实 FS 持槽，退出仅 flush 已通知路径。
- **剩余签收**：copy/fork/migrate/delete capture、无重计、坏读保源、短月/period、完整采集和实际退出。

### 12. P3 图片/引用、草稿及远程资源 — `source-only`

- **JPEG 源链**：显式 `previewExecutable` → Rust 在 GUI 初始化前的 `--jpeg-preview-worker` → Node bytes-only private worker → preview service/Root。retire/shutdown 等 input callbacks/child/stdio/encoder 真收口，原图留 host。
- **JPEG 子集**：输入 ≤8 MiB、边 ≤4096/16M pixels、Linux RLIMIT、header/每 scan entropy/量化表/EOI、EXIF、派生 PNG ≤512 边/96 KiB。当前已接 8-bit Huffman sequential/progressive/multi-scan strict proof，≤256 scans、≤128×1024×1024 coefficient visits、全谱引入、首 SOS 后 DQT 固定；zune 仅负责真实像素解码。arithmetic/lossless/hierarchical/non-8-bit 与超预算输入明确 unsupported；CMYK/ICC 等色彩兼容性及其他 decoder 限制保留限定状态，无普适 JPEG 承诺。旧 Photon/SDK resize 风险路径维持隔离。
- **双击/草稿源链**：`attachment_panel.rs` / `image_preview.rs` → `image_reference.rs` / `conversation_pane.rs`，当前真实 ID 的 ordered frozen 快照计算编号并在 UTF-16 选区插入；`native-draft-store.ts` / `native-draft-service.ts` → G1 bind/load/save → `draft_persistence.rs` / Composer/Root。私有正文/图片/引用独立 Store，坏读保源；loadedTarget、hidden/rebind、CAS、实际 Window flush 与附件/引用面板原子恢复守门，既存 session Send-clear 亦核 needsBind。
- **生图源链**：`image-generation.ts` builtin WeakMap → `policy-client.ts` / FD3 chunks → `policy-pipe.ts` / Bridge private claim → `native-generated-images.ts` / `native-generated-image-service.ts` 私有 Store。中央 `agent-service.ts` 注入 observer/claim；`generated_image_panel.rs` 与 Root 接 metadata 事件、G1 有界 preview/ref；原正文参考图输入复用文本引用及既有 SDK 字面路径门。原认证/额度/新路径/no-replace/失败不重试规则继续保留，实际收费请求另获许可。
- **远程源链**：`native-remote-resources.ts` Node 受控 HTTP(S) → `agent-service.ts` 路由 → `history_pane.rs` / `remote_resource_panel.rs` / `read_only_view.rs`。Root 真实 click typed intent 核 entry/branch/source receipt；preview 仅有界白名单投影。协议/凭据/重定向/字节/像素预算与 child 只读限制均在源链内；Node strict DNS/public-IP pinned 请求无 auth/cookies/redirect/raw-image 投影，只返有界 PNG；success-method 白名单特许 G1 响应。每次明确点击创建 fresh service，前次实际 shutdown/pending 收口前拒新请求，无自动重试；真实网络及 positive-close 仍待授权验收。
- **剩余签收**：JPEG strict 子集有效/截断/尾随/尺寸炸弹/方向/实际 helper 退出；双击 ID/顺序/IME/迟到、跨重启草稿/坏读/partial/CAS、生成私有回执单次消费/后台来源、远程重定向/取消/真实 close。草稿列表 opaque owner snapshot/cursor、metadata projector、消息预算分页已有90项/12页与旧 owner/重启拒绝进程收据；坏读后 unbound save 拒绝覆盖调用前门，已绑定 Store write 故障事务仍待验；最新跨重启进程、JPEG 选图与草稿落盘/关闭证据见工作台表，完整恢复目视仍待验。

### 13. Markdown / 渐显 — `source-only`

- **源链**：`history_pane.rs` 复用成熟 Markdown AST；`native_markdown_blocks.rs` 原创 owned block/leaf 渲染及语言/主题/管线 highlighter cache，经 `native_markdown_reveal.rs` 的实际 StyledText prepaint/paint receipt 控制可见准入，history/live 同序且仅播放新后缀，保 row/Entity 身份。
- **工具来源**：Node 实际 SDK tool entry 的 `_pionSdkToolEntry` 在实际 append/manager identity 核验后进入 Bridge/`LiveToolReceipts`；最早未用真实 IDs 匹配与首次显式展开 gates 已接源码，历史补入保原资格。
- **配置与许可**：`PION_NATIVE_REDUCED_MOTION` / `PION_NATIVE_FORCED_COLORS` 是显式开发配置，无系统探测承诺。缓存依赖 `gpui_base` 为 Apache-2.0；原创 renderer 无复制依赖实现，许可与素材仍保发行门。
- **剩余签收**：高亮/缓存失效、真实可见 glyph receipt、屏外与排队期限、历史/live 新后缀、工具组首次展开及被动补入、只读/noReveal、开发配置与复杂几何/跨后台矩阵；P7 加固范围保持。

## 实施缺口与验收缺口分账（当前静态源码）

八域注册仅证明入口覆盖。对照 `feature-contracts.md` 的 P4、工具与能力、原生斜杠命令、提供商及使用总览章节，以下原实施缺口已闭合源码，实际服务与 UI 签收继续保 G4：

| 范围 | 精确入口与当前缺口 |
| --- | --- |
| Usage UI/后台 | `p4_usage.rs` 展示完整 project/model/day 分布并分页；AppSettings 月起始日持久化与原原子队列共路，interactive 按保存设置默认开启 collector，只读八方法不扫；完整 ledger 保源、无裁剪 |
| Models 冷态目录 | providers + models.json metadata 仅沿固定 SDK 1.4.0 与五项 source hash 读取，无凭据/SDK 启动；完整私有目录与两行 snapshot 分页守32 KiB Composer 总预算。现存 runtime 精确命令从完整私有目录 resolve，动作守 capturedBackendId；冷态主模型应用明确 unavailable |
| Commands 原生动作 | typed navigation 由实际 Root 采用原 target/remap 与 one-shot panel ticket；plan/YOLO、clone SessionEffect、Auth 筛选后显式按钮、quit flush 已接原动作。原 pending 核心仍 unsupported；导航不派发模型 |
| 私有 clipboard | G1 request→ALS actual assistant→Root armed UUID/epoch/ticket、UTF-8 SHA/64 KiB 全文→GPUI write→typed ACK。超预算拒绝无截断，无 OS 读取/子进程/Portal；ACK 仅 interface-submitted，closing narrow keeper 保原 ACK，physical document close unknown 无自动重试；尚无实际系统 clipboard 测试 |
| Sessions fork | 共用 public SDK snapshot 发布 helper，metadata-only/empty branch 走 wx/sync/close/no-replace；SDK snapshot 已含 user 可 flush。v7 empty branch 失败保原位；v11 copy/fork 图片 prefill/header/ancestry/源 bytes 与目标 revert，v15/v18 migration/effect ACK、v19 delete/new-draft/CAS 已有限定正面实际收据 |

fork 发布由 shared public SDK snapshot 与 helper 共路，parent cache 清理沿真实 published WeakSet journal 与原 ledger Promise；physical success、UI retired、ledger failure 独立保事实。published 后 verify/fsync/全部 close 已正面收口仍记 committed，owner adoption 可独立拒绝；accepted partial/unknown source 阻自动重试。POSIX file+directory 与 Windows file-synced/verified 仅限正常软件边界，无断电保证；原 SDK writer/no-replace 边界保持。

Capabilities `native-p4-capabilities.ts::execute` 的 update/policy.set/reset/question.set 与 captured mode lease 已调用原 Bridge/Store，`p4_capabilities.rs` 已显示 desired/available/applied；本机定向 busy FIFO 与当前 direct composition 三 gate 已有限定正面；完整 FIFO UI/deny/后台/ABA 属原验收门。Tasks owned receipt、Git/Workflows/Sessions 实际服务和 Usage collector 已有中央接线，其完整来源、取消、局部成功、close 与 UI 矩阵继续验收。Auth、私有生图/远程资源、Markdown paint、草稿恢复与混合拖排按上文各自保 G4；现有软件 GPU 收据仅限该实例 llvmpipe。

## 当前剩余门（G4 待签收）

1. **当前收敛与审计**：同步后源码、full/types/Rust/Node 构件与限定 Git、Workflow 维护/正确 partial cleanup、Session effects/active-delete/CAS/重启、目录/设置、三 gate FIFO 和当前子代理正面来源已集中收敛，详见工作台。以下保留旧 v15b、v7–v19/source04 等历史范围。工作流 resume 为合成中断，旧09 strict SDK0 失败保原 qualification false；v18 argv harness 与 revert 强制全停断言失败各保原范围。旧 v5/v13 Core partial/未知 marker 保源，无 PID/年龄清除；新 qualified 实例仅依所属真实 close 收据记账，旧未知实例保留。busy02 qualified 仅签所属 case；原 assert/driver exit1/publication、busy01 无 SDK 且 observer 保留未 kill/未签 normal stop、source01–03 外部 fixture 失败保审计；source04 独立 qualified 仅签目标来源矩阵及正常收尾，原 assert/driver false 保留，G4 仍待后续 UI 联合验收。
2. **八域完整 UI/故障矩阵**：Models 忙态/坏读及真实服务；Capabilities 限定 busy FIFO 与当前三 gate direct composition 已验，完整 FIFO UI、deny/快跳待验；Tasks 完整来源/TTL 实际过期/GUI child readonly；Workflows real crash/完整交互；Sessions 混排/故障/IME/late ACK；Usage 全历史 lineage/period/已绑定坏写；Commands 参数/忙态/export/实际 OS clipboard。v19 的菜单/Store/现存 backend apply、同根重启偏好及会话 take→select→apply→ACK 仅签所属实际断言；Nav G1 metadata 保进程范围，八页 UI 逐域签收继续等待。
3. **P3 承接与真实窗口**：跨重启草稿/A-B/JPEG 目视恢复、双击引用/IME、Markdown paint/reveal、资源/生图私有回执及完整窗口矩阵待验。修后 restore-display 已 normal-close，用户点错直接退出，恢复目视检查尚缺；用户暂缓重开，保留 UI/G4 待验。项目内 picker 已 Ready/选 PNG-JPEG；受控 OS FileChooser proxy 尚缺精确 onlyFileChooser 边界，未启用，产品支持性另评估。
4. **独立准入**：原认证、登录/真实模型与收费、远程资源网络、真实项目 Git 与工作流副作用各自许可；最新恢复窗口仅五种 Git metadata argv/JPEG、软件 llvmpipe，无 Portal/D-Bus/截图/远程输入。既有失败/authorized termination 与 normal-close 分层保留，P4 固定范围保持，新增转期须明确决定。
