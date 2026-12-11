# A／B 最终真实调用链反查

范围：原 inventory 的 A01–A35、B01–B17，共 52 个唯一分组。已读全部 `final-*.md`、`integration-*.md` 和根目录 `integration-node-tests-final.md`，随后反查当前源码。进入前检查工作树，保留已有修改。本批只编辑委派的 Bridge／Rust 数据流和 UI 源；未改 wire、agent_client、main、response chunks、Screen、共享文档、任务或其他 owner 的 IO／Store／协议。

## 本批实际修漏

- Bridge：删除能力 setter／runtime replacement **已 reject** 后按 `closeUnknown` 建立的 capability、cwd、sessionPath quarantine，以及它的全部派生读门、字段和断言调用。真实 `applyPromise`、`controlDispatchPromises` 仍等原 Promise；RuntimeHost 自己的真实资源操作仍归原服务。保 deny／plan／ceiling／trust 和执行权限 pipe。
- Bridge：删除 MCP 显示的死 `providerReloading` 门，删除撤销全局 boolean 对另一后台 FIFO／队列／验证修复的阻挡，删除 mode／command 因全局 New flight 而拒绝当前明确操作的门。`nativeBackendAvailable` 仅核该实际 backend 与该 backend 的 apply Promise。
- writer：`Promise.allSettled` 后只以真实 process barrier 结论决定进程归属；其他已 reject RPC 携旧 `closeUnknown` 标签也结束本次。已证明未 spawn，或原 child 已 exit 且全部 stdio.closed，释放原 backend；原 child／RPC pending 持原屏障。
- Queue：已 settle 的 unknown Send 不再安装行 fence；unknown Edit 保原恢复凭据，退出下一明确动作的拒门。真实 flight 保槽；实际 Applied／已取回 payload 的行仍等待对应 State 显示退休，防已完成动作在旧行上重复出现。零自动重发。
- Workspace：`/resume`、`/verify`、`/clone` 浏览、设置 `/name`／`/compact`／`/export` 和 effect Take 退出普通媒体／其他命令／全局 mutation／其他来源草稿的组合 busy 前置。实际命令 flight、实际目的地交接和当前空稿／Entity／IME 采用核验继续保留。菜单启动、随选择复核及取出退出 organizer/list 首读成功前置；真实行目标与 Select ACK 保留。
- 删除 `freeze_rewind_editor`、`model_runtime_pending`、`runtime_trust_can_progress`；删除恒 false 的 recovery `holds_selection` → `rewind_holds_selection` → Workspace／owner_pump／catalog_navigation 整条兼容链。相关旧测试改核原实际 Resume／Start／State 行为。
- 普通正文／预览／虚拟标题与 SDK 身份退出本域 NUL／小额字符门：draft Send／reply、文本引用插入、文本预览、Take payload、历史 anchor／backend／run ID、虚拟 organizer 名称与标题、侧栏 request／session ID。真实 cwd、文件路径及 Git 分支名字的 OS 格式检查保留。

## 逐组结果

“已清”指原额外失败升级／广域门已退出；下表明确列出保留的真实对象与格式。边界外新发现的具体代码在下一节逐符号交父级整合，绝未将其写成已运行通过。

| ID | 当前真实调用链与结论 |
|---|---|
| A01 | 已清。`agent-pipe` 请求解析 catch 可关联 id 时返回当次失败；真正损坏 frame、实际 input/output IO 结束沿连接 owner。 |
| A02 | 已清。`agent_wire::receive`／guardian 的 established connection 对坏显示、扩展字段、旧 sequence、坏关联 response 局部处理；原 ticket/method/epoch 与实际 frame 解码保留。response-chunk 接线原样保留。 |
| A03 | 已清。Node publish 返回局部失败／缓存 invalidation；Rust `cached_display_invalidated` 经 Workspace／Workbench 的实际 State、Git status、验证及生图读取恢复。clipboard 仍为原一次性系统 intent，零重放。 |
| A04 | 已清。BackendChat／BackendDrafts 消费匹配响应释放原 flight；普通载荷错误无全连接退休。Ready／Failed／Closed 仅服务真实 transport/child 生命周期，Fault 后仍收实际 Closed。 |
| A05 | 已清。`graphics_frame::register` 普通 draw 错误跳当帧；真实 GPU identity/completion fault 仍交同一 shutdown owner。 |
| A06 | 已清。guardian 原 child.wait／worker.join 收尾，源码无永久 park。实际丢失 join／child 收据仍持原 pending 对象；无 PID 推断完成。 |
| A07 | 精确保留真实资源。`shutdown::Receipts` 的 retained 对应 GPU completion 未获证据、视频真实 worker/child 或 picker 原 Future；普通 UI-store／picker 已 Ready 错误局部结束。 |
| A08 | 已清。Bridge native delete/migrate finally 释放本次 reserve，普通 ledger/metadata/FD 返回错误无路径 quarantine；真正已接纳的 source/stage read／close Promise 留原 fact。 |
| A09 | 已清。`sessions`／`session-source` 真实 invoke Promise 与 effect/journal 保留，settled failure 不建 unknownMutation 后续拒门；Rust 菜单随精确选择继续。 |
| A10 | 已清。`git-source::owned`／`worktree-helper` runner 真实 Promise 收口后局部返回；无 never Promise 或返回失败后隔离。实际 child／stdio／mutation lane 留原 owner。 |
| A11 | 已清。`RunStore::load` rejection 清 loadPromise，普通写错可明确再次保存；首次坏 JSON 保源，真实队尾仍 await 原写入。 |
| A12 | 已清。Verification 初读错误可明确 load 修源，普通 persist failure 结束当次；actual load/write 与运行 cancel Promise 保原 owner。 |
| A13 | 已清。Ledger 返回错误无永久 uncertainty 位；rename 后 cleanup/durability 错误保已发布事实。真实 wx 锁与事务只清本实例 inode，未 settle IO 仍持原 Promise。 |
| A14 | 本域额外锁已清。Rust unknown edit 仅保精确恢复 ticket／payload，不挡下一明确动作；pending/parked flight 核真实 run。Node `queue.ts::request` 的剩余拒门见边界接线 1。 |
| A15 | 已清。未知 Send／普通 rejected/remove 不安装后续 fence；只有实际 Applied／取回完成的旧显示行保原 run 的状态退休依据。匹配请求收口后用户可再明确操作。 |
| A16 | 本域失败锁已有明确 RetryDraft → Bind/CAS 重读，保当前用户正文，零 Send/Clear 重放。真实 journal flight 和坏源保源保留。底层 `draft_persistence::valid_params` 仍有普通文本 NUL／32 项等接受门，见边界接线 2。 |
| A17 | 已清。RewindDraft 仅保 ticket/CAS/恢复内容；无 editor freeze、全局 transaction／selector hold。恢复采用核实际 Entity、当前完整空稿及最终回执，用户新编辑保持。 |
| A18 | 已清。`BackendReading::request_get` 与 `ReadingSession::retry_failed_read` 同 scope 可明确重读；成功读后才 capture/save，失败保旧锚点；单个真实 FS RPC 持槽。 |
| A19 | 已清。`DraftCatalog::refresh` 明确重建 scan，128页／4096行总门退出，失败保原目录；旧分页 RPC 仍收原响应。 |
| A20 | 已清。UI preferences 明确保存先重读已修复源，已知坏字段局部保留、有效字段采用，普通 close 错误结束当次；原文档／真实 publish Promise 保留。 |
| A21 | 已清。Node attachments/text-references 普通 close 返回错误局部结束，原 read/close pending 仍在各自集合。Rust retired media/reference ticket 只排空旧请求。 |
| A22 | 已清。候选 helper 返回失败无 unknownClose 永久位；真实 helper Promise 归原 child close，Rust 新来源与退休 ticket 分离。 |
| A23 | 已清。picker Future Ready 错误清原 request；真正 Pending 保原 Future、receiver 与 App owner。 |
| A24 | 已清。通知普通 runner reject／缺 receipt 返回当次失败，真实 helper Promise 单独等待实际 child close，零人工 never／host deadline。 |
| A25 | 已清。插件实际 manager/CLI Promise 收口后 failed 释放 mutation，明确后继动作继续；安装／移除沿同次明确动作，原 SDK／child/stdio owner 保留。 |
| A26 | 已清。本批删除 capability replacement 已 reject 后的 quarantine 及 cwd/path 派生锁；原 applyPromise 持有实际 SDK replacement 到 settle，普通 metadata/error 仅作本次错误。 |
| A27 | 已清。本批删除 capabilityControl 已 reject 后的 quarantine；原 captured client、真实 control Promise、执行模式／权限关联保留。 |
| A28 | 已清。native-extensions MCP close barrier 观察实际 operations；普通已 reject 清当前 observation，RuntimeHost 后续原 lifecycle 可继续。真实未 settle shutdown operation 保原 Promise。 |
| A29 | 已清。`mcp-status-observer` actual handler pending 时返回已确认缓存，零叠加 handler；本批删除 Bridge 无 writer 的全局 providerReloading 显示门。实际旧 handler Promise 仍归同 host。 |
| A30 | 已清。Bridge prepareToolReceipt 的 client/scope `seen` 为完整去重；SQLite query/transaction/rollback 故障降级本 scope 内存，后继来源继续。archive 失败仅属于该 SQLite 对象，费用单次消费和活动依赖闭包保留。 |
| A31 | 已清。publication fact 无源／子路径 quarantine；已 published 的真实文件保路径／warning，实际 FD／close Promise、SDK child、lineage 和 no-replace 保留。UI adoption 另核原 intent。 |
| A32 | 已清。导出普通 reject 释放本 backend export flight，新明确操作用新 scratch；实际 writer Promise、no-replace 文件发布、恢复路径保留，无全局历史拒门。 |
| A33 | 已清。Auth 普通 read/操作失败可明确重选；原 operation/challenge/link/reply 的实际 mutation／opener Promise 和秘密通道保留，无普通读取期间隐藏回复／额外确认。 |
| A34 | 已清。policy-pipe 交付失败 reject 原生图 callback；已生成／保存／费用事实保持，零永久 await／自动重发。第四权限 pipe 与 execute lease 原样保留。 |
| A35 | 已清。本批复核并收窄 writer allSettled：只有真实 process barrier 决定退出事实；UI 5秒只结束当次等待。原 child exit＋全部 stdio.closed、全部原 writer RPC settle 后释放后台；真正未结束仍持原对象。 |
| B01 | 已清。Bridge assertHistoryAvailable 仅宿主关闭；本批删除撤销全局位对其他后台 FIFO／队列／修复的门，以及 New flight 对当前 mode/command 的门。原后台 historyMutation/stop/apply 实际 owner 保留。 |
| B02 | 已清。provider 凭据变更只退休该 provider 实际 idle runtime；branch deletion 只核目标 cwd 的 writer/启动/审批。无全池 idle/启动前置，原真实 mutation 与权限保持。 |
| B03 | 已清。conversation sending/aborting/externalMutations 按 selection scope 关联，Rust parked_sends 分持旧目标回执。新选择的明确 Send 不被旧 SendReceipt 清掉。 |
| B04 | 已清。BackendChat runtime RPC 按当前 persisted target／local route，Abort 按当前 target；旧真实 RPC 留 parked/owner，其他目标 Stop 继续。 |
| B05 | 已清。本批再去 resume／verify／clone 浏览、settings commands、effect Take 的无关组合 busy；普通导航停驻原 editor。当前 IME、真实目的地交接、写入采用与本 backend flight 保留。 |
| B06 | 已清。media/reference 旧 source flight 存 retired ticket map；当前 source 可操作。当前完整稿采用／rich paste/媒体删除回执仍核原 Entity、draft revision 和实际 picker Future。 |
| B07 | 已清。Composer／模型搜索／项目搜索／归档导航读取原 Input 当前 marked range；最近 preedit latch 无额外首击拒绝。draining 仅原搜索 IME 自然收尾，不另造导航等待。 |
| B08 | 已清。会话／项目／菜单／Composer 依当前实测 pose、clip、row identity/owner 命中，省整段 motion 与 first_mouse 拒门。宿主渐亮渐暗、快速反向、真实拖动／焦点／IME 仍保持。 |
| B09 | 已清。本批去 Workspace 菜单 organizer/list ready 前置；菜单由真实行生成 source，跨目标仍沿原 Select ACK 后调用整理服务。实际 CAS／明确删除确认及目标身份保留。 |
| B10 | 精确保留实际 setter。模型／思考的单真实 writer 和最后明确目标继续；模型浏览仅当前确认 selection，原 runtime/cold catalog，零 Start/Resume。普通失败无持久 gate；实际 pending_at 核当前选择。 |
| B11 | 已清。BackendPool starts Map 仅同 key 去重，独立 key 并行；startWithLimit 无 evictOldest 调用／容量前置。旧显式 evictOldest 无生产 caller，未作为保留的准入政策。 |
| B12 | 精确保留实际 FIFO。原 backend agent_settled、prompt/steer/control/checkpoint Promise 到齐才自动下一项；本批去跨后台撤销位。单项已 invoked 零自动重发，准备失败等下一明确动作或可靠后继事实。 |
| B13 | 已清。Native Stop 直接捕获 client.abort，Rust 不先读 State；保可选 backend ID、cached SDK ID 和同目标实际 Abort pending。 |
| B14 | 精确保留内容采用。Take/ACK、当前完整空稿、fresh destination、Entity/IME/revision 防覆盖用户稿；本批去无关命令／媒体／其他 source draft busy。纯导航无空稿要求。 |
| B15 | 已清。history continuation／root ticket／sourceRevision/branch/entry/index 保实际来源，index_attempt 在实际准入后记录、明确 RetryHistory 清当次。失败不逐帧重试，原正文／轨道／锚点保持。 |
| B16 | 已清。PanelReadQueue settled 只结束实际 flight，失败保后继计划；旧计划拒迟到覆盖 dirty 表单，真实读取 Promise 保原槽。 |
| B17 | 已清。registry 按实际 target/资源及 read/write operation 拆 lane；已成功写后显示错误回 operationCompleted 占位，Rust receive 结束请求并保真实显示，零伪造值／变更重发。 |

## 越界源的精确整合点

以下保留原文件，供父级直接接齐；它们来自本轮真实源码，含早先报告遗漏的链。

1. `src/host/native/conversation/queue.ts::createNativeQueueService.request`：`unresolvedEdits.get(editKey(p))` 后的 `method !== 'queue.edit' || !sameEdit(...)` 仍返回 `edit-recovery-pending`，挡已 settle unknown 后下一明确 send/remove；`pending` 仍是整个连接一个 Promise。Rust 已取消 unknown 拒门，请 Node owner 去该额外拒门，保 edit payload 精确恢复和每个真实 scope/run flight，零自动重发。
2. `native/gpui/src/draft_persistence.rs::valid_params`：`ids` 仍 `a.len() <=32`；Save 的 `text.as_str().is_some_and(|s| !s.contains('\0'))` 仍挡合法正文。`DraftKey::parse` 的 cwd4096、target sessionPath4096 仍为人工长度门；sessionId 的 NUL 限制属于 SDK 标识，须与真实路径区分。`conversation_state.rs::ConversationTarget::valid` 的 `text(s,max)` 同样混用字段长度/NUL，`ConversationTarget::matches_snapshot` 另有 backendId NUL 门。本批已清应用层调用门；请共享纯格式 owner 同步这些底层接受函数，保真实 OS path NUL/绝对格式、CAS、safe integer、opaque UUID 及身份关联。
3. `native/gpui/src/backend_commands.rs::submit`：当前 `flight: Option` 是整个命令显示 owner，真实 pending 会挡不同 command／source；`needs_idle_saved_session` 仍旧命名。本批 Workspace 供应的资格已改成仅当前已确认 saved source，读／复制／导出不依赖 queue/busy；如父级继续拆独立 command 显示 flight，须连 `owner_event` 的 actual clipboard prepare/apply/ACK 生命周期一起改，保真实系统 owner。当前真实 command Promise 单槽在表内精确保留，未掩称基础。
4. `src/main/agent/agent-bridge/session-source.ts::{openCachedSessionManager,openCurrentSessionSource}` 仍要求 `assertNotQuarantined` callback。本批删除了 Bridge 路径 quarantine 的状态／断言／所有调用点，两个旧 helper 参数暂传 `() => {}`；请其 owner 删除这两个必需参数及四个 callback 调用，再同步 Bridge 两个调用，无需恢复旧隔离。
5. `native/gpui/src/backend_interactions.rs::resolution_pending` 已无生产 caller，来自本批取消广域审批组合门；可由该 owner 删除。`src/main/agent/types.ts::CapabilityRuntimeState.quarantined` 已无生产写入或 Bridge 消费，`backend-pool.ts::evictOldest` 是无生产 caller 的旧显式 API，仍有该旧字段读取；它不参与 start 准入。可由 types owner 同步删除旧字段及该死 API／常量测试，避免恢复 policy。
6. `backend_workspace/organizer_projection.rs::InitialOrganization::read` 的 2 MiB、nofollow/nonblock、多步读取仍属初始本地 IO 投影；本批仅清其虚拟字符串 NUL 门，按 IO／Store 分工保原读取。该读取失败只丢初始布局展示，不再挡菜单动作；若父级清全部 C/D 接受额度，应把此实际本地读点交 IO owner 改普通完整读取，保原源及实际文件错误。

## 实际验证

- 离线 Cargo，原缓存、`--bin pion-native-dev backend_chat::queue_`：12 个纯测试通过，覆盖本轮 unknown 后继操作与实际 flight、原 run/owner、原队列状态。
- 同配置 `sdk_text_with_nul_remains_available_to_explicit_send`：1 个纯测试通过。仅核应用层 Send；底层 journal Save 接受门已如上精确指出，未用此测试代签 Save。
- Mock Node：`final-bridge-cleanup.test.ts`、`backend-pool.test.ts`，2 文件13项通过；无 RuntimeFactory/真实 SDK／child。
- 最终 mock Node 重跑：新增 `final-a-b-recheck.test.ts` 加上述两个文件，3 文件17项通过。新增纯 mock 覆盖 tagged capability rejection 后明确重选、原 control Promise pending 不提前释放、process 已完成但旁路 RPC 携旧标签不再隔离、其他来源 New/rewind 不挡当前 runtime。日志 `/tmp/final-a-b-node-final.log`。
- 最后 Cargo 精确尝试 `backend_chat::runtime_state::tests`，编译被并行范围外 `native/gpui/src/live_projection.rs:10` 的退休 `TOOL_LIMIT` import 阻断。命令未进入测试；后继 preview 测试因 `&&` 未执行。日志 `/tmp/final-a-b-runtime-final.log`。最早 queue 12项／NUL 1项的真实通过属于各自当时快照；未将它们冒称最后整个并行工作树通过。
- 本域 source `git diff --check` 通过；报告脚本核表格恰好52行、52个唯一ID，严格为完整 A01–A35／B01–B17。已复核当前 AGENTS，按委派保共享说明原样。
- 未执行 types、完整 build、GUI、真实 SDK/Git 写、网络、Auth、profile、系统输入或收费请求。Cargo 编译 test target 的收据与真实窗口行为分开。
