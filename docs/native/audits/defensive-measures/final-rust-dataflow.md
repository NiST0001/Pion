# Rust 数据流终轮复核（103 ID 对照）

范围：仅本轮指定的 backend_chat、drafts、media、references、Workspace 五个子模块及 reading/catalog/takeover 文件；保留全部既有改动。本表逐 ID 记录本域事实，域外状态交对应 owner，未将域外组计作本域完成。

## 已落地的完整数据流

- Send：`composer` 只核当前 route/完整稿 → `BackendDrafts::send` → 当前目标 runtime/trust → 原 RPC。切源将旧 SendReceipt 放入 `parked_sends`；旧回执归原 route/journal，不清当前 SendReceipt。Stop 只查当前 target 的 Abort。实际 wire pending 继续留原 owner。
- Queue：当前 target/run 的 pending、unknown、retained 和行 fence 各保原身份；旧选择的真实 flight 分别存入 parked map。unknown edit 可明确重取原结果；retained 不再阻其他行。普通 rejected/remove unknown 结束该次；可能已 invoked 的未知 Send 仍拒重发同一 run，其他行和会话可继续。
- Draft：UNKNOWN/CONFLICT/INVALID/OCCUPIED 增加现有 RetryDraft 的明确 CAS 重读路径；读取只 Bind，不恢复旧正文、不重发 Send/Clear。成功绑定新 CAS 后按当前编辑器保存。坏源保持原文件，真实未结束 RPC 保原槽。未知 Clear 的 accepted_clear 由同次明确重读退休，业务门可恢复。
- Rewind：原 ticket/CAS/恢复内容独立停驻；未知结果和 staged 恢复均退出整稿 transaction 冻结。状态 offer/recover 不调用 freeze_rewind_editor，导航保持可用。采用仍核明确 offer、Entity、当前完整空稿、CAS、真实目标和最终编辑回执；发生新编辑就保用户稿。用户清空后可明确查看原结果，旧空稿 revision 不再形成永久恢复死门。
- Media/References：退休真实 RPC 存入 ticket map；新 source 可请求，旧响应只排空旧 ticket。旧 prepared、preview 和 paste 回执均守原 selection/稿；旧 preview/paste 回包保留当前新预览/粘贴意图。已退休 RPC 的生命周期持续跟踪到实际响应/Closed/join。
- 模式：状态栏退出媒体、队列编辑、草稿事务、全局命令/审批/rewind 前置；所属模型 setter 与入口的实际 IME 保留。新稿本地模式意图省去 Send/Start 前置；Workspace 普通命令入口与 Send 省去互相的广域 busy 门。
- 历史：index_attempt 关联 selection + 已提交正文根 ticket + sourceRevision，实际 Index 准入成功后才记录；明确历史重读清当次 attempt。保失败后逐帧静默、完整历史/早期索引、轨道、阅读锚点、渐显与全部既有几何。
- 退出参考文本预览接收端 8 KiB、路径 4096、候选响应长度 40 和 label 512 的额外小门；候选请求的 limit=40 仍为当前单页生成参数，沿原协议处理，响应解析按实际数组范围。

## 逐 ID

| ID | 本域结论／精确保留或域外边界 |
|---|---|
| A01 | 域外 agent-pipe 当次参数错误；本域只消费所属响应。 |
| A02 | wire 域外；本域继续核 epoch/method/ticket，不将旧响应清当前 flight。 |
| A03 | display_recovery 域外，未改；已有历史/轨道保留。 |
| A04 | owner 生命周期域外；真实 Fault/Closed/join 仍沿原 owner。 |
| A05 | GPU 帧故障域外。 |
| A06 | 子进程 wait/join 域外；本域持原 RPC 至实际收口。 |
| A07 | OS picker/GPU shutdown 域外；本域 media 退休仅收显示权。 |
| A08 | Node 会话迁移域外。 |
| A09 | Node session-source 域外；本域菜单仍守精确目标选择 ACK。 |
| A10 | Node Git/helper 域外。 |
| A11 | RunStore 域外。 |
| A12 | Verification Store 域外。 |
| A13 | usage ledger 域外。 |
| A14 | unknown edit 保原 target/backend/run，明确 Retry 只取回原结果；pending/unknown 跨源可并存，迟到回包保当前编辑。Node 对应 map 由 Node owner 核验。 |
| A15 | 8 条保留额度先前已退出；本轮移除普通 rejected/remove unknown fence。Applied 防旧行再点，未知已 invoked Send 防同 run 重发；后置匹配 State 的真实行消失可解除。 |
| A16 | 现有 RetryDraft 覆盖普通已结束 uncertain/conflict/坏回执，显式 Bind 采用新 CAS，保用户正文；坏源读失败继续保原文件。原实际 pending、CAS 与成功后发布保留。 |
| A17 | RewindDraft 仅持恢复证据；恢复请求/offer/staged 内容退出整稿与导航冻结。实际采用继续核明确意图及原 Entity/稿/CAS；新编辑保当前稿。 |
| A18 | 已清行复核：BackendReading 同 scope request_get 可明确重读；ReadingSession::retry_failed_read 经已有目录刷新调用，失败保原位置，成功才恢复 capture/save。单个实际 reading RPC 槽仅串行原 FS 读写，未作为编辑/发送前置。 |
| A19 | 已清行复核：DraftCatalog::refresh 重建 snapshot，旧页真实 pending 仅待原响应收口；失败保旧目录，成功完整替代。128 页/4096 行总门已退出，未添 tick 自动重试。 |
| A20 | UI preferences Store 域外。 |
| A21 | Node 媒体 FD 域外；本域退休 flight 不阻新来源。 |
| A22 | Node listing 服务域外；本域 references 退休 map 只释放原请求。 |
| A23 | picker Future 域外；本域沿原明确事件接纳。 |
| A24 | 通知 helper 域外。 |
| A25 | 插件服务/UI 域外。 |
| A26 | runtime capability application 域外。 |
| A27 | Node capability control 域外；本域模式按钮省广域 busy。 |
| A28 | MCP shutdown 域外。 |
| A29 | MCP handler 实际 Promise 域外。 |
| A30 | 工具费用去重事务域外。 |
| A31 | session publication 域外。 |
| A32 | export scratch/writer 域外。 |
| A33 | auth operation 域外。 |
| A34 | 第四权限 pipe 域外且沿原执行许可保留。 |
| A35 | history writer 实际屏障在 Node；本域 Stop 不核其他路径 RPC。 |
| B01 | Node Bridge 广域准入域外；本域 actual mutation_pending 仅生命周期事实，发送/模式/媒体入口不复用其全局值。 |
| B02 | Git mutation 域外。 |
| B03 | Node conversation selection mutation 域外；本域通过 parked_sends 配合跨选并发，原回执仍交原草稿 owner。 |
| B04 | runtime_rpc_in_flight 按同 persisted target 或同 local route；Abort 按当前 target；旧 SendReceipt 停驻，当前新 Send 不被旧响应清除。 |
| B05 | 状态按钮、省普通命令互斥、新稿模式与 Rewind 恢复导航已接；slash_modes.rs 和 chat_projection.rs 在其他 owner 范围，见下方精确接线。 |
| B06 | 媒体与引用后台 flight 拆为当前 intent + retired ticket map；当前来源操作、发送不受旧 source 真实 RPC 限制。媒体同稿采用仍核完整 receipt，已删除项 journal CAS 沿原事务。 |
| B07 | Composer/IME UI 域外；本域保 completed_backend_draft_receipt 的真实 IME 采用门。 |
| B08 | sidebar/topbar 按压、亮度及 64px/260ms 页面动效域外，未改。 |
| B09 | 菜单退出 Rewind 全局导航门；原实际行、target、selection ACK 和用户删除确认保留；Organizer Store 写入仍由对应服务持原 owner。 |
| B10 | 模型 setter 域外；状态模式只按当前 selection 的 models.pending_at 检查真实 setter。 |
| B11 | BackendPool 域外。 |
| B12 | FIFO 派发在 Bridge，未增自动请求；本域保 Queue run 身份，未知 invoked Send 无重发路径，新增明确输入独立沿正常 Send。 |
| B13 | Stop 直接 query 当前目标，无额外 State 前读，其他 target Abort 不挡当前 Stop；原实际同 target Abort 与 owner pending 保留。 |
| B14 | SessionTakeover 原 effect.take/ACK、明确源稿与 fresh target、最终已采用修订保留，属内容交付；导航与恢复 hold 已分离。空稿核验仅用于内容采用，纯浏览由外层导航 owner 处理。 |
| B15 | 原 continuation/root/branch/SDK 关联保留；index_attempt 加正文根 owner，明确 RetryHistory 清当次门；source_refresh 延续核当前 HistoryWork/root，普通失败不触发逐帧重试。history_browser/history_index 具体格式实现域外。 |
| B16 | PanelReadQueue 域外；本域不添加读取失败常驻门。 |
| B17 | Node business registry lanes 域外。 |
| C01 | deny/ask/allow 在执行层，保留。 |
| C02 | 执行风险分类域外，保留实际执行权限。 |
| C03 | codemode 费用授权域外。 |
| C04 | plan 执行白名单域外；模式 UI 资格已简化，执行权限保持。 |
| C05 | ceiling/父级工具范围域外。 |
| C06 | trust 执行保留；本域只在真实当前 project trust mutation 时暂缓当前发送，不因其他项目阻塞。 |
| C07 | SDK/profile 注入域外。 |
| C08 | Auth/opener 域外。 |
| C09 | 只读/interactive mode 与 owner 身份保留，媒体请求只交 Interactive owner。 |
| C10 | 本域所有真实 target/backend/run/epoch/CAS/entry/root 身份关联保留，来源失属只退休旧显示权，未添跨 source 业务锁。 |
| C11 | clipboard typed ACK 域外；本域保所属 rich paste 的完整稿捕获。 |
| C12 | Node 媒体 FD 校验域外；本域只核实际 metadata/context 与本机文本引用实际支持格式，未添 FS 探测。 |
| C13 | 草稿原 CAS/坏源保原/成功后提交保留；普通已结束错误通过现有明确 Bind 重读恢复，零事务重放。 |
| C14 | ledger capture 域外。 |
| C15 | Git 写入快照域外；本域会话整理仍交原 target。 |
| C16 | branch-delete 域外。 |
| C17 | 插件 install/remove 域外。 |
| C18 | 权限 pipe/真实执行 owner 域外，保留。 |
| C19 | 工具来源和收费域外；本域仅投影既有工具组。 |
| C20 | Markdown/link 导航域外；本域历史显示与跳转 owner 仍保真 entry/root。 |
| D01 | G1 实际帧/整数 ticket 范围归协议；本域媒体/引用不加更小接收额度。 |
| D02 | wire 输出队列域外，未改。 |
| D03 | 已清行复核：本域无 32 项/8组/8MiB/3MiB/24MiB 总门；再去 8KiB 文本预览、4096 路径与候选接收小门。真实 Vec/Buffer/ID、CAS、metadata 格式和 G1 帧保持。 |
| D04 | decode_thumbnail 为共享 decoder；本域无独立 96KiB/512 接收门。参考文本预览接收上限已退出。 |
| D05 | helper/decoder 子进程域外。 |
| D06 | SVG parser 域外。 |
| D07 | 图片 codec 域外；本域分类复用现有 IMAGE_ATTACHMENT_TYPES，未新建白名单。 |
| D08 | text_transport 域外；DraftReceipt/metadata 仍按既有传输交付，未新增分块额度。 |
| D09 | 模型目录分页域外。 |
| D10 | 设置字段额度域外；本域 References limit=40 仅为当前明确候选页生成参数，接收不再拒大数组。 |
| D11 | PTY/journal 域外。 |
| D12 | URL/opener 域外；本域未启新 helper。 |
| D13 | 图像/atlas 软件拒门域外。 |
| D14 | GPU 固定 ABI 域外。 |
| D15 | 设备/math/BVH 域外。 |
| D16 | F12 值域域外。 |
| D17 | 帧时钟与节能调度域外，未改变动效。 |
| E01 | SDK 启动预检域外。 |
| E02 | 开发缓存/staging 域外。 |
| E03 | GPUI 入口/首帧时序域外。 |
| E04 | profile pipe 域外。 |
| E05 | profile writer 域外。 |
| E06 | migration 域外。 |
| E07 | install 维护域外。 |
| E08 | candidate/launch/许可域外。 |
| F01 | ComputerUse 源码退出由对应 owner 核验，本域无替代入口。 |
| F02 | ComputerUse capture/control 域外。 |
| F03 | ComputerUse model gate 域外。 |
| F04 | ComputerUse marker/维护域外。 |
| F05 | ComputerUse 专属额度域外。 |
| F06 | ComputerUse 原生 helper 域外。 |

## 父级精确联查（越界文件未编辑）

1. `backend_workspace/chat_projection.rs::update_panel` 的 Send/模式/媒体按钮资格应与本轮 `Workspace::composer`、`status_control_admission`、`media_selection` 一致；原 `.media.is_busy()`、`.commands.pending()`、全局 `.chat.mutation_pending()` 若仍用于当前按钮，会遮住已开放的数据路径。
2. `backend_workspace/slash_modes.rs::slash_mode_ready`/`mode_action_selection` 应只保原 backend setter、当前选择与 IME；本域 status/control 与 command 入口已省普通 command/审批/队列/媒体门。当前该文件由其 owner 继续修改。
3. `backend_workspace/workbench_host.rs::rewind_holds_selection` 仍调用 `Recovery::holds_selection`，本域该方法现在固定不持工作区 selector，故其全部调用者已沿原入口允许导航；原实际 recover flight 仍持自己 guard/RPC。可后续由该 owner 删除兼容方法及无效 hold 接线。
4. `composer_view.rs::freeze_rewind_editor` 已无本域调用，可由 UI owner 删除死方法；本域未改 UI 源码。真实 content adoption 继续走原 `adopt_editor`。
5. Node queue/conversation 需对应保 target/run/source 局部 lane，Rust 新选择现在可准入；Node owner 联查真实 Bridge writer 与 FIFO，未知已 invoked 消息保持单次派发。

## 实际验证

仅 Rust 1.98.1、既有离线 Cargo 缓存、bin 纯单测过滤；无完整 build、GUI/headless 窗口、SDK/network/profile 操作。

- queue_edit 4、queue_remove 4、BackendMedia 9、BackendReferences 5、草稿明确重读 1、退休 Send 独立结算 1，均已实际通过。
- 前两次编译曾被其他 owner 的 `backend_interactions/auth_input.rs` 旧 `valid_reply_length` import 挡住；随后集成源码已消除此错误，最终上述测试目标完成增量编译。
- queue_remove 首轮发现当前 project TrustSet 的真实在途门在拆 global gate 时遗漏，补回与普通 Send 同源的 `trust_pending_for_project`，重跑 4 项通过；未扩大为跨项目门。
- `git diff --check`（本域文件）通过。日志 `/tmp/final-rust-dataflow-compile.log`、`/tmp/final-rust-dataflow-backend_chat__queue_remove__tests.log`、`/tmp/final-rust-dataflow-backend_media__tests.log`、`/tmp/final-rust-dataflow-backend_references__tests.log`、`/tmp/final-rust-dataflow-retry_reopens_only_known_journal_failures.log`、`/tmp/final-rust-dataflow-retired_send_settlement.log`。
- 尚未执行真实 GUI/IME/用户资料/SDK/收费验证；这些结果未由纯单测代签。
