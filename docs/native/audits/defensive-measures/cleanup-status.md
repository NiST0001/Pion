# A–F 额外防御清理实账

后续实现、保留规则及隔离验证见[跨层清理接续](cross-layer-cleanup.md)。下表与验证数字保留原 103 组快照。

## 口径与最终范围

按用户要求复核[原清单](../../gpui-defensive-measures-inventory.md)的全部 **103 个审查分组**（A35／B17／C20／D17／E8／F6）。103 是组织口径，组内可含多个政策、实现及消费者。本表逐行写清已删除分支与实际保留规则；原“35 已清／44 部分／3 待处理”只属早期快照，已由多批实现及最终联动替代。

多批额外失败锁、广域准入、软件小额门与ComputerUse活源清理已落地；文档最终静态检查发现的C02权限说明解析遗留裁剪也已移除，并补核完整说明回归。下表的“已清＋保留”明确标出混合组边界；8 个执行权限组（C01–C06、C09、C18）逐项保留具体授权规则。真实未 settle 的 Promise／Child／FD／GPU／picker Future、实际类型与 codec、固定 ABI、checked 数学以及用户明确配置继续执行。普通返回错误局部结束，零自动重发。正式候选、许可证及 G4–G7／真实 GUI 验收独立。

证据来自本目录 `final-{a-b,c-d,e-f,node-io}-recheck.md`、全部 `integration-*.md` 和当前源码。后续报告及父级联动收口了早期报告的跨文件交接；早期“父补源码”项及最后的C02权限说明解析裁剪均已收口。验证按快照单列在 [complete-validation.md](complete-validation.md)，最终类型、Node306项／Rust94项定向及Node开发／生产、Rust默认构件收据均已取得，实际范围见验证页。

## A：失败扩大与持续锁存（35）

| ID | 当前结果 | 实际删除／保留证据（路径相对仓库根） |
|---|---|---|
| A01 | 已清 | `src/host/agent-pipe.ts` 可关联且递增 requestId 的参数错误回当次失败；真实 frame/IO 故障归原连接。 |
| A02 | 已清 | `native/gpui/src/agent_wire.rs` 坏关联响应局部结算、忽略旧响应／事件并接纳扩展；原 ticket/method/epoch、物理帧和顺序关联保留，chunk 中间块保持 pending。 |
| A03 | 已清 | `agent-pipe.ts` 显示失败发布缓存 invalidation；`backend_workspace/display_recovery.rs`、Workbench 接 State／权限／提问／Auth／Git／验证／生图恢复。Git 原 status 读保后继 dirty 与旧审查；clipboard 单次意图沿原 ACK，零重放。 |
| A04 | 已清＋保留 | `read_only_owner.rs`／BackendChat／BackendDrafts 匹配响应释放原 flight，普通载荷错误无全连接退休；Ready/Failed/Closed 只跟真实 transport/child 生命周期，Fault 后仍收实际 Closed。 |
| A05 | 已清 | `glass_window/graphics_frame.rs::register` 普通 draw 错误跳当帧；真实 device identity/completion fault 交原 shutdown。 |
| A06 | 已清＋保留 | `agent_client.rs::own` 删除永久 park；guardian 等捕获 child.wait、worker.join，真实未收口仍持原对象，无 PID 完成推断。 |
| A07 | 已清＋保留 | `glass_window/shutdown.rs::Receipts` 仅持真实未完成 GPU／视频 worker/child／picker Future；普通 UI Store 和 Ready picker 错误局部结束。 |
| A08 | 已清 | `agent-bridge.ts` native delete/migrate 普通错误无路径 quarantine，finally 释放本次 reserve；ledger 后置错误 warning，真实已接纳 IO／writer Promise 持原资源。 |
| A09 | 已清 | `business/session-source.ts`／sessions 删除 unknownMutation 后续拒门；真实 invoke Promise、journal 与已发生 effect 保留。 |
| A10 | 已清 | `business/git-source.ts`／worktree-helper 删除 never、quarantined 与 runner reject 永久等待；原 child/stdio、mutation lane、部分成功事实保留。 |
| A11 | 已清 | `main/run-store.ts` 首读 rejection 清 loadPromise，写错可明确再次保存，去 failed/failure 长期锁；坏 JSON 保源，真实队尾等待原写入。 |
| A12 | 已清 | `main/verification.ts` 首读失败清 loading，明确 load 可重读修源，普通 persist failure 当次结束；真实 load/write/cancel Promise 保留。 |
| A13 | 已清 | `usage-ledger-store.ts` 删除 uncertainty/unknownCloses 实例锁；发布后 cleanup/durability 错误保成功 warning，下一明确事务可清自身锁；真实 wx inode、事务与未 settle IO 保留。 |
| A14 | 已清 | `conversation/queue.ts` 按 cwd/path/session/backend/run 分持 invoke+retain Promise；unknown edit 保精确恢复 payload，去后继 send/remove 拒门，其他 run 独立。 |
| A15 | 已清 | `backend_chat/queue_{edit,remove}.rs` 去 MAX_EDITS、retryable=false 永久门及普通 unknown fence；实际 Applied／取回完成旧行按原 run 等 State 退休，flight 保真实 pending。 |
| A16 | 已清 | BackendDrafts 明确 RetryDraft→Bind/CAS 重读，保当前稿；`draft_persistence.rs` 去 ids32、正文 NUL／路径长度门；真实 journal flight、CAS、坏源保源。 |
| A17 | 已清 | RewindDraft 保 ticket/CAS/恢复内容，删除 editor freeze、全局 transaction／selector hold 及恒 false 兼容链；采用核原 Entity、完整空稿、IME/revision，用户新稿保留。 |
| A18 | 已清 | `backend_reading.rs`／ReadingSession 同 scope 明确重读；成功读后 capture/save，失败保旧锚点，真实 FS RPC 持槽。 |
| A19 | 已清 | `draft_catalog.rs` 明确 refresh 重建 scan，去128页／4096行；旧分页响应仍收，完整成功替代旧目录，失败保原目录。 |
| A20 | 已清 | `system/ui_preferences.rs` 显式保存先重读修复源、逐字段接纳，去普通 close 错误长期锁与整份额外拒绝；未知／坏字段保原 JSON，真实发布 Promise 保留。 |
| A21 | 已清 | `media/{attachments,text-references}.ts` 普通 close rejection 局部结束，去服务级 unknownClosures 和跨请求 busy；原 read/close Promise 集合继续观察。 |
| A22 | 已清 | `media/references.ts` helper 返回失败无 unknownClose/全局 busy；每次真实 helper Promise 归原 child，Rust 退休 ticket 只收旧请求。 |
| A23 | 已清 | `system/file_picker.rs` Ready 错误释放请求；Pending 继续持原 Future/receiver/App，未以停止等待推断完成。 |
| A24 | 已清 | `system/notifications.ts`／helper-runner 去 never、unknown 集合、host deadline；每次原 child/stdio Promise 收口后回当次结果。 |
| A25 | 已清 | plugins 实际 manager/CLI settle 后失败释放 mutation；明确安装／移除单次 prepare→mutation，无第二确认或自动重装；实际 pending 持原 owner。 |
| A26 | 已清 | Bridge capability replacement 已 reject 后的 quarantine、cwd/path 派生锁删除；实际 applyPromise 等原 SDK replacement settle。 |
| A27 | 已清 | Bridge capabilityControl 已 reject 后 quarantine 删除；captured client、真实 control Promise、执行权限／模式归属保留。 |
| A28 | 已清 | native MCP close barrier 观察实际 shutdown operations，普通已 reject 清本次 observation；真正 pending 原 Promise 继续等待，无永久 failed 位。 |
| A29 | 已清 | `mcp-status-observer.ts` 去 shared busy/cache admission，Bridge 去死 providerReloading 门；每次 handler Promise 归原 host/generation，迟到结果拒当前发布。 |
| A30 | 已清 | completed-tool-receipts 的 SQLite query/transaction/rollback 故障降级同 scope 内存去重；失败只归该 archive 对象，单次费用、完整 seen 与活动依赖保留。 |
| A31 | 已清 | session-publication 去发布后的重复证明与源／子路径 quarantine；已 published 路径保成功 warning，原 FD/close Promise、lineage 与 no-replace 保留。 |
| A32 | 已清 | export 普通 reject 释放本 backend flight，去全局历史／导出未知锁；后继明确导出新 scratch，原 writer Promise/no-replace/恢复路径保留。 |
| A33 | 已清 | Auth 普通读／操作失败可明确重选；单次 prepare→begin，已 accepted 后显示失败回 operationCompleted，保 operation/challenge/link 和真实 credential/opener Promise。 |
| A34 | 已清 | policy-pipe 交付失败 reject 原生图 callback，去特殊永久 await；已生成／保存／费用事实、execute lease 和第四权限 pipe 保留。 |
| A35 | 已清＋保留 | process-exit／Bridge stopHistoryWriter 的5秒仅结束 UI 等待；普通已闭错误无 quarantine，原 child exit＋全部 stdio.closed＋writer RPC settle 后释放该 backend，真实未结束持原屏障。 |

## B：宽准入与串行门（17）

| ID | 当前结果 | 实际删除／保留证据 |
|---|---|---|
| B01 | 已清 | Bridge assertHistoryAvailable 仅宿主关闭；去迁移／导出／Git／撤销全局门及跨 backend rewind/New 位，保所属 historyMutation/stop/apply 的真实 owner。 |
| B02 | 已清 | NativeGit 去全池 idle 前置；provider 变更只处理该 provider runtime，branch delete 只核目标 writer/启动/审批，保 deny/trust 与真实 mutation。 |
| B03 | 已清 | conversation sending/aborting/externalMutations 按 selection；Rust parked_sends 留旧目标回执，新选择明确 Send 独立，旧 finally 只结算原 owner。 |
| B04 | 已清 | BackendChat runtime/Abort 按当前 target，旧 RPC 留 parked owner；跨目标 Stop 可继续，实际同目标 flight 保槽。 |
| B05 | 已清 | resume/verify/clone 浏览、settings commands/effect Take 去媒体／其他命令／其他 source draft 组合 busy；纯导航停驻 editor，实际交接／IME／本 backend writer 保留。 |
| B06 | 已清 | BackendMedia/References 旧 source flight 分持 retired tickets；附件／引用准备去跨请求 busy，采用核实际 Entity/draft revision，picker 原 Future 保留。 |
| B07 | 已清 | Composer／模型／项目搜索读取原 Input 当前 marked range，去最近 preedit latch 首击门；draining 仅原搜索 IME 自然收尾。 |
| B08 | 已清 | 侧栏／项目／菜单／Composer 按当帧 pose/clip/row owner 命中，去整段 motion/first_mouse 拒门；真实拖动、焦点、IME 及宿主亮度反馈保留。 |
| B09 | 已清 | 菜单去 organizer/list 首读、catalog_source_ready 和无关 workbench flight 前置；真实行生成 source，跨目标等 Select ACK，写入 CAS／明确删除确认保留。 |
| B10 | 已清＋保留 | BackendModels 保当前 target 实际 setter 单槽和最后明确目标；浏览只读 runtime/冷目录，零 Start/Resume；普通失败无持久 gate。 |
| B11 | 已清 | BackendPool 去跨 key 串行、满额硬拒和旧 quarantined 消费；starts Map 仅同 key 去重，原真实 start Promise 保留。 |
| B12 | 已清＋保留 | FIFO 去跨后台撤销位；仅所属 agent_settled、prompt/steer/abort/control/checkpoint/完成监听 Promise 到齐自动下一项，已 invoked 零重发。 |
| B13 | 已清 | Native Stop 直接 captured client.abort，去 State/sessionInfo 前读；可选 expectedBackendId、cached SDK sessionId、同目标真实 Abort/historyStop pending 保留。 |
| B14 | 已清＋保留 | effect Take/ACK 去无关 command/media/source draft busy；内容采用仍核 fresh destination、当前完整空稿、Entity/IME/revision，纯导航无空稿前置。 |
| B15 | 已清 | history continuation/index/root ticket 保真实来源，index_attempt 在实际准入记录，明确 RetryHistory 清本次；普通失败保正文／轨道／阅读锚点，无逐帧重试。 |
| B16 | 已清 | PanelReadQueue settled 仅释放原 flight，失败保后继计划；旧 generation 拒覆盖 dirty 表单，真实读取 Promise 保槽。 |
| B17 | 已清 | registry 按实际资源／target/read-write 拆 lane；成功写后显示失败回 operationCompleted。BackendCommands 与 Workspace command_intents 按 BTreeMap 根 ticket 分持 callback；去 commands.pending 广域门，同 target 实际 writer 冲突仍核。 |

## C：权限与一致性（20）

| ID | 当前结果 | 实际删除／保留证据 |
|---|---|---|
| C01 | 执行权限保留 | tool-permissions／Bridge 每次执行核 deny/ask/allow，YOLO 仍核 deny；真正选择 receipt 和 lease 保留。固定120秒／checkpoint30秒 host timer 删除，ToolPermissionRequest.timeoutAt=null 表示无 host deadline，明确请求期限照常执行。 |
| C02 | 执行权限保留 | 路径／network／MCP 风险仅用于真实工具授权和 canRemember：风险及 forced once 请求无会话／项目长期允许；shell 高风险关键词只提示，审批依 shell 与 network 策略。普通显示control/NUL／长度附加门已去，OS路径NUL格式保持。`tool-permission-request.ts::parseToolPermissionMetadata` 的 summary500/detail4000 遗留裁剪也已删除，保完整授权说明。 |
| C03 | 执行权限保留 | codemode 外层每次披露额外模型费用并 forced allow-once，任一相关 deny 拒执行；8 calls／5分钟 host 门已删。原 SDK execute Promise、parent abort、usage 唯一消费保留，零收费／生图自动回退。 |
| C04 | 执行权限保留 | plan-mode/capability-policy 保计划只读 builtin 白名单与真实来源交集；控制绑定 captured backend。去 capability 元数据／description 字节及条目额度，未扩大计划执行集合。 |
| C05 | 执行权限保留 | capability/subagents 保 defaultTools、执行 ceiling、父可见 builtin、父子 before/afterToolCall 和实时 deny/checkpoint，子代理无插件／递归。固定100/1000/结果小门删；用户 maxParallel/maxTurns/maxResultChars/timeoutMinutes 照常执行。 |
| C06 | 执行权限保留 | getProjectTrust／capability-mcp 在实际项目配置、spawn/!command/OAuth／Git 执行前核 trust；冷目录只读公开 SDK metadata，零认证／runtime 启动，无 hash/version 启动预验。 |
| C07 | 已清＋保留 | SDK/profile/credential 根由组合入口注入并固定所属 Bridge；model-catalog 读实际 SDK 公开 metadata，无精确版本/hash重复读及目录总量门，缺真实导出按实际加载错误。 |
| C08 | 已清 | Auth 单次 prepare/begin、无 opener 前置／二次确认；OpenLink 明确动作，URL 可手动复制。成功 accepted 后显示错误保成功，原 operation/challenge/link/reply、私有密钥及实际 Promise 保留。 普通SDK提示及ProviderAuthUi默认10分钟、提示／选项／回复裁剪与URL4096门也已清；明确SDK／Question期限、原signal和私有设备码合同保持。 |
| C09 | 执行权限保留 | agent-pipe/service 与 Rust Owner 的显式 interactive/readonly 控制真实写操作；只读不建 SDK runtime、不派发写／授权。显示与 chunk 放开沿原模式，不授予执行权限。 |
| C10 | 已清＋保留 | 去4096身份寿命、路径／ID长度、exact字段数和显示条目小门；backend/client/run/selection、CAS、sourceRevision、entry/input/tool join 仍关联真实对象，safe integer/UUID 数学格式保留。 |
| C11 | 已清＋保留 | clipboard 去1-copy及64KiB软门；每次 Map 原 request/document/hash/ticket 和 typed ACK，明确未派发局部失败，旧ACK只结算自身。完整大 event 已接 chunk，无自动系统重放。 |
| C12 | 已清 | image-inputs/attachments/text-references 用普通 realpath→O_RDONLY→一次FD读取→真实close，去 nofollow/nonblock/多轮stamp及全局 reader busy；真实原字节、codec、用户指定生图参数／预算、OS路径格式保留。 |
| C13 | 已清＋保留 | atomic-json-file 保 wx/write/sync/close/rename 与发布后提交内存；普通错误队尾可显式重试，坏JSON保源。Display完整readFile和真实源文本CAS，去12MiB/64KiB及重复路径证明。 |
| C14 | 已清＋保留 | migration/clone/fork/delete 的普通 ledger capture 错误降 warning，无先统计成功才业务成功门；ledger 仍按真实 session/entry/lineage 去重，原 capture/FS Promise 与发布事实保留。 |
| C15 | 已清 | Git 普通 stage/unstage/selection/discard 去全仓前读，核目标 path/patch/content；commit 核真实 HEAD/index，省无关 unstaged fingerprint。实际 guard/mutation lane、明确确认、冲突 preview receipt 和部分成功事实保留。 |
| C16 | 已清 | branch-delete/worktree-helper 去 merged/ignored-clean/唯一登记及 rename clean 预拒；直接非force worktree remove、branch -d/-m，Git真实结果、目标成员及原FS/child owner保留。 |
| C17 | 已清 | plugin install/remove 一次明确 prepare→manager mutation，去风险ticket/第二轮apply/UI；普通返回失败可再明确操作，原CLI/SDK Promise与资源通知归属保留。 |
| C18 | 执行权限保留 | policy-client/pipe 的第四继承pipe、真实execute参数WeakMap/digest/toolCallId/name/cwd、单次lease保留；deny/defaultTools/plan/ceiling逐执行检查。图像传输额外总量及小chunk门已去，真实G1序列/SHA与授权保持。 |
| C19 | 已清＋保留 | 去tool/subagent/task摘要、条目／包／记录配额及源显示白名单小门；保真实assistant/toolCallId/root receipt、私有widget优先消费、单次usage与活动依赖。图片实际codec及安全索引保持。 |
| C20 | 已清 | Markdown沿原parser，去重复URL/secret导航拒门；公开Responses summary_text去字节/行/字段名单及字符清洗，未知host来源原样显示，私有thinking仍opaque，真实assistant来源保持。 |

## D：格式、容量与资源（17）

| ID | 当前结果 | 实际删除／保留证据 |
|---|---|---|
| D01 | 已清＋物理帧保留 | G1四字节长度与物理1MiB、UTF-8/JSON和ticket/sequence保留；去逻辑response/event二次1MiB、depth/nodes、单字段与请求槽软件门。serde_json unbounded_depth已接，guardian两类中间chunk静默；私有大文本request沿原textTransfer，未泛化所有request。 |
| D02 | 已清 | agent-pipe去4MiB累计输出、普通28＋保留4槽和额外headroom门；原FIFO/write callback回压保留，response/event每块真实written后续块，history baseline只末块written才可复用。 |
| D03 | 已清 | Node Store/shared/draft/rewind/Rust UI全链去32项／8组、8/3MiB单份、24MiB组合与metadata小门；保opaque ID/UUID、真实scope/CAS、有序原Buffer/Vec和G1。 |
| D04 | 已清 | preview/history/display去96KiB、源8MiB、接收512、图数／部件／decode聚合额度；project_slots单参数接扩展字段与实际有序partIndex。512仅生成目标，真实codec/base64/PNG/JPEG与checked像素保持。 |
| D05 | 已清 | Node/Rust JPEG helper去RLIMIT、12秒kill、stderr即失败与第二白名单；可选orientation失败取NoTransforms。BE-u32/PNG布局、现有decoder、真实input callbacks/child/stdio/encoder Promise保留。 |
| D06 | 已清＋格式实现保留 | svg_source/animation去1MiB/1600×900/节点/深度/属性/轨道/关键帧额度；XML/usvg及既有数值SMIL/translate/scale/rotate保持，未适配动画静态回落；无新增脚本/网络加载能力。 |
| D07 | 已清 | background_image/image_attachment用现有ImageReader no_limits，去64MiB/8192/16MP预拒及格式附加名单；实际device上传尺寸/checked RGBA和原codec支持保持，AVIF/HEIC接收与decoder能力分层。 |
| D08 | 已清＋传输保留 | text transport去16/32KiB小门及原文NUL拒门，按完整JSON转义后G1大小选Unicode边界；opaque ID/target/sequence/offset、真实upload/download receipt保持。 |
| D09 | 已清 | model/plugin页接受去32行接收／目录总量／字段小门，host按完整G1 envelope试页；snapshot/provider/model双offset与tuple、SDK实际clamp保持，本地UI分页无数据丢弃。 |
| D10 | 已清＋用户配置保留 | 设置去300分钟、100并发、1000轮数、结果和provider字段产品上限；正安全整数与Node真实timer floor(0x7fffffff/60000)=35791分钟、null提问保留。用户明确maxParallel/Turns/结果/timeout执行，模型context/output真实关系保持。 |
| D11 | 已清 | PTY去活数量、输入500/16KiB、输出256KiB/128段及Rust会话/IME门；完整VT按实际G1输入分帧，原顺序/sequence/onExit/Node ABI保持，8退出快照只作LRU缓存。 |
| D12 | 已清 | URL/remote/helper去8KiB、单pending、host kill、header32、公网DNS pin/remoteAddress与redirect/cookie/encoding拒门；普通HTTP(S)及gzip/deflate/br沿真实socket/request/response close，明确动作和来源保持。 |
| D13 | 已清 | renderer/replay_atlas/graphics_frame去1GiB图像、16MiB atlas、32MiB accepted-underlay软件门；所有实际图像足迹仍checked核算，device维度与真实分配错误保持。 |
| D14 | 固定ABI保留 | chat_glass/frame_underlay/lens共用256描述符、8字mask、三source/crop、80B LensInput与32B去重参数；它们直接参与host缓冲/着色器索引布局，无额外单端软件拒门冒充ABI。 |
| D15 | 已清＋数学保留 | wgpu renderer去256MiB实例上限，texture用实际device维度²×16、storage用设备buffer/binding较小值，2MiB仅初始分配；finite clip、checked stride/bytes/u32索引与BVH depth64/leaf4实际算法保持。 |
| D16 | 已清 | control_spec区分滑杆刻度与存储数学域，finite合法值可超滑杆上端，render scale正finite；非法env flag回各自默认，可选capture坏配置只结束截图请求。bool/blur离散类型、正几何、显式0/继承/reset保持。 |
| D17 | 已清＋真实调度保留 | background/SVG/video去focus/visible/active冻结；明确Pause/reduced-motion/forced-colors、单真实SVG worker和宿主帧钟保持；cache随device/source/input失效，灯/控件失属即时退休，原亮度渐变与反向续接保持。 |

## E：启动、独立端口与维护（8）

| ID | 当前结果 | 实际删除／保留证据 |
|---|---|---|
| E01 | 已清 | dev-native/capability-mcp用实际SDK文件与loadMcpConfig公开导出，去精确version/patch/hash运行预验；固定host/profile根、第四权限pipe与真实导出保持。正式candidate/补丁准备审查独立。 |
| E02 | 已清 | cache失效只旁路，去祖先权限递归、重复FD/source/binary stamps、facade/moduleIds精确来源拒门、无用stageIdentity；真实Vite graph、输出imports、mkdtemp及清自身stage inode保持。 |
| E03 | 已清＋真实启动保留 | GPUI唯一入口、Rust/Node真实就绪、原device首完整帧present后业务启动保持；真实child close即使非零也可清自身stage并报告原错误，未close的原child/build持资源，无旧前端回落。 |
| E04 | 已清＋协议保留 | profile-pipe去16KiB/双帧及5秒期限，使用真实G1；可关联单调参数错仅回原id，JSON允许扩展。真实version/ID/framing、私有stdio、shutdown/EOF、Store/write callback保持。 |
| E05 | 已清 | ProfileWriter去failed poison、任意marker扫描；releasePromise本次settle释放，部分marker写错只清捕获wx inode。参与式他者锁、自身inode及真实drain/close Promise保持。 |
| E06 | 已清 | migration去字节门、整批重复读／多轮证明／目录inode plan hash与未知锁扫描，去requestId96/模块suffix拒门；显式新target、真实schema/plan/raw/hash/no-replace及原FS/lease drain保持。 |
| E07 | 已清 | native-install去根／父目录递归canonical、重复路径/nlink与旧launcher按新生成器hash拒门、ID80门；unlink边界核inventory实际inode/bytes，no-replace/prefix wx/原FD pending保持，用户profile原样。 |
| E08 | 已清＋发行独立 | launch runtimeOnly去发行pins/祖先IO/Wayland环境预拒，交互继承正常环境、只读保隔离；真实平台/架构/runtime文件及child exit/close/stdio保持。candidate、license/release证据和release blocked未改。 |

## F：ComputerUse 完全退出（6）

| ID | 当前结果 | 实际删除／保留证据 |
|---|---|---|
| F01 | 已清 | native/computer-use、main/computer-use与Agent入口删除，runtime/Bridge无开发flag/nonce装配，无optionalCuaMCP替代。 |
| F02 | 已清 | capture/control Service/Bridge/shared类型及Portal选源链删除；普通模型工具deny/trust/plan/ceiling/第四pipe保留。 |
| F03 | 已清 | computer-use-model-gate、taint/facade/watch ACK活源删除；独立Codex生图原授权与认证归属保持。 |
| F04 | 已清 | coordination与computer-use-maintenance CLI删除；旧marker、用户文件、维护资料、许可证与历史release文字保留。 |
| F05 | 已清 | 专属预算、frame fence及动作协议随功能退出，无新可选注册／额度替代通道。 |
| F06 | 已清 | Portal/PipeWire/GPU readback/virtual_input helper及其park/accounting删除；普通GPUI/媒体真实未settle资源仍归原owner。 |

## 验证与交付边界

本表编辑仅阅读源码、报告与静态diff，零构建／测试／GUI。当前逐项源码结论与各批运行收据分层；最终总批／Node和Rust构件通过收据已记入[完整验证](complete-validation.md)。旧 cleanup-final-validation.md 和早批报告保持原快照，原编译交接已由后续联动接齐，未抹去曾失败／未运行事实。

真实GUI、SDK/Auth、网络、用户资料、收费、平台、安装发行及迁移G4–G7独立验收，本轮源码清理完成范围不延伸到这些验收。
