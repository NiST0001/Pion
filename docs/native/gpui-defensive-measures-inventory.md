# 防御相关审查分组与源码索引（待逐项决定）

> 口径更正：103 是本文件的审查分组数。分组内包含多个实现分支，组间也存在共享逻辑；相对 Pi SDK 的额外政策完整数量仍待核定。新增来源、重复层级及16文件样本见[过度加层复核](gpui-defensive-overengineering-audit.md)。

## 范围与阅读方式

- 用户选择：**先列出，再逐项决定**。本轮只读源码并编写此清单；没有删除生产逻辑，没有运行测试、构建、GUI、真实资料、认证或提供商操作。
- 基于当前 `feature/gpui-migration` 工作树，包含已有未提交改动。CodeGraph 指向另一工作树，其结果未作为本清单现状证据。
- 按作用编号为 103 个**审查分组**。A 组列失败扩大与长期锁，B 组列正常操作之间的阻断；C–F 组列授权、校验、资源和工具策略。分组数只是索引；新增政策、重复执行位置及正常宿主管理需要进一步分开统计。
- “建议”只是审查意见，尚待用户选择。`缩小` 指限制到原操作／原会话／原资源，或区分实际 pending、明确失败、已发生部分效果。`待定` 指产品取舍。删除后的影响是源码推导，运行频率尚待实测。
- 本清单覆盖日常 GPUI 入口和主要共享后端，并单列显式工具与实验能力；完整新增政策数量仍待逐条归因去重。末尾列出未逐行审完的源码、SDK、插件及驱动范围。
- 所有路径相对仓库根；行号对应本次盘点快照，后续编辑可能移动。下表的“无复位入口”限已核当前实例实现。

## A．失败扩大、失败后持续锁存（35 项）

| ID | 现存机制、触发条件 | 阻断范围／解除方式 | 删除或收窄的影响；建议 | 源码位置 |
|---|---|---|---|---|
| A01 | Node 在业务 Promise 外解析请求；参数 schema 错误直接退出收包循环 | 整业务连接退休，同连接无恢复 | 可识别请求 ID 的字段错误可回当次失败；坏帧另处理。**缩小** | `src/host/agent-pipe.ts:360–407`；`src/shared/desktop-protocol/agent.ts:151` |
| A02 | Rust 收到额外字段、未知响应、sequence 缺口或 Owner 票据不匹配，统一 Fault | 整 Owner 失效；面板层旧回包通常只拒本次，两层处置不同 | 区分过期响应、可忽略扩展与无法解释的帧。全删会混淆原请求及新结果。**缩小** | `native/gpui/src/agent_wire.rs:708–775`；`native/gpui/src/read_only_owner.rs:145–163` |
| A03 | 未配置恢复域的事件投影失败／拥塞，直接 retire | 整连接退出 | GitSnapshot、VerificationRuns、生图元数据已有重读路径；VerificationLog 只能恢复尾部；clipboard 是一次性系统意图。应逐通道处理。**优先缩小** | `src/host/agent-pipe.ts:333–354`；`src/shared/desktop-protocol/native-display-invalidation.ts:6–22` |
| A04 | Ready/Failed/Closed 单向 Owner；Fault 后 Chat、草稿、阅读、模型共同退休 | 同实例无 reconnect；Closed 收原 pending | UI 可保留局部显示；新连接需独立收旧请求。**待定：恢复方式及退休范围** | `native/gpui/src/read_only_owner.rs:65–132`；`native/gpui/src/backend_chat.rs:1407–1437`；`native/gpui/src/backend_drafts.rs:914–925` |
| A05 | 任意 `state.draw()` 错误都进入整窗 shutdown | 图像预算、布局错误与 device loss 走同一路；closing 后持续退出 | 普通帧错误可保上一帧／业务并提示；真实设备故障另处理。**优先缩小** | `native/gpui/src/glass_window/graphics_frame.rs:26–33`；`native/gpui/src/glass_window.rs:1792–1797` |
| A06 | guardian IO worker panic 后保关闭 sender 并永久 park；CloseFailure 也保 pending 状态 | 当前业务 owner／最终退出屏障持续等待 | 可结束 owner，但需独立记录未确认线程／资源。**待定：去永久 park，保资源事实** | `native/gpui/src/agent_client.rs:465–485,634–657`；`native/gpui/src/read_only_owner.rs:188–213` |
| A07 | picker／GPU／视频收尾出现 unknown，Root `retained=true` 否决退出 | 保 App、窗口、设备和 PID，无当前清除入口；输入此前已退休 | 正常 drain 与永久保进程可拆开；直接销毁在用 GPU 资源有后果。**待定：退出策略** | `native/gpui/src/glass_window/shutdown.rs:7–18,91–142`；`native/raytrace/src/renderer.rs:1452–1465` |
| A08 | Native delete/migrate 在 stop 前令 `invoked=true`；其后 ledger、偏好、校验等任何异常保留事务 | `sessionMigrationInFlight` 全局门及路径隔离；未找到普通恢复清门。另一会话发送也检查此门 | 分开真实 FS 未收口、部分成功、普通 metadata 失败；其他会话可继续。**最高优先缩小** | `src/main/agent/agent-bridge.ts:5761–5772,5789,5835–5838,5871,5884–5905`；`:1607–1616,4833` |
| A09 | 会话整理以 `invoked/committed/completed` 推定 unknown；未逐类核实际收尾 | 锁整个 session source 后续变更，snapshot 可读；无明确复位入口 | 普通校验／后置错误可保部分效果并结束当次；真实原事务另持有。**优先缩小** | `src/host/native/business/session-source.ts:75,142,221–235,303`；`src/host/native/business/sessions.ts:180–207` |
| A10 | Git/worktree runner rejection 或缺 closeReceipt 推定 unknown，加入永不完成 Promise；FD close 拒绝也隔离 | 整 source 读写、mutation lease、shutdown 受影响 | 部分明确 `spawnNotExecuted` 也未采用；正常有 receipt 的非零退出已局部失败。应分类，保实际 child 观察。**最高优先缩小** | `src/host/native/business/git-source.ts:79–91,145–175,231–233`；`src/host/native/business/worktree-helper.ts:129–169`；`src/main/command-runner.ts:94–119` |
| A11 | RunStore 首读、序列化或 mkdir/write/rename 失败设置 `failed=true` | 无重读／清除；get/list 可读，后续 create/update/write 拒绝；空闲 Send 在 prompt 前 create run，也受影响 | 普通保存失败可再次保存；坏初读仍应保原文件。**优先去普通写错永久锁** | `src/main/run-store.ts:108–116,177–181,214–275,390–407`；`src/main/agent/agent-bridge.ts:4879–4880,4898` |
| A12 | Verification 初读失败设置 storageError，load 复用失败 Promise | 后续策略／运行／保存受阻；无显式重读解除 | 提供修源后重读；避免默认值覆盖坏源。普通保存错误已经按当次结束。**缩小** | `src/main/verification.ts:227–264,371,413,815–833` |
| A13 | Usage Ledger 显式 closeUnknown 锁存；rename 后 sync／清锁失败仍返回失败 | 后续全部账本事务拒绝；普通清锁失败有 retryRelease，uncertainty 无复位 | 分开“已发布但清理失败”和“未发布”；否则可能重复上层效果。**缩小** | `src/main/usage-ledger-store.ts:135–143,206–218,252–288` |
| A14 | 队列取回错误／坏回包留下 Node unresolvedEdit 和 Rust unknown；retryable=false 无本次恢复入口 | 同连接跨会话 queue edit/remove/send 被挡；恢复成功或 owner Closed 清除 | 保原 run 的取回数据，开放其他 run；未知 take 可能已发生，勿重发原消息。**优先限域** | `src/host/native/conversation/queue.ts:39–42,74–112`；`native/gpui/src/backend_chat/queue_edit.rs:26–27,47–61,154–174`；`native/gpui/src/backend_chat/queue_remove.rs:108,137–140` |
| A15 | Queue send/remove/edit 安装行 fence；取回保留结果最多 8 条 | 原 target/run 受 fence；更晚 scoped State 条件满足后释放，取回 payload 实际恢复后释放 | unknown Send 防重复应限原行；明确 rejected/remove 普通失败的 fence 可另删。8 条是人为额度。**缩小／待定额度** | `native/gpui/src/backend_chat/queue_remove.rs:35–69,170–207`；`native/gpui/src/backend_chat/queue_edit.rs:6,75–78,140–159` |
| A16 | 草稿 load/bind/CAS/媒体错误或 save/clear uncertain 挡 journal 后续操作 | 原 source 的读写受限；部分普通读失败可 retry，uncertain/conflict 缺同类恢复 | 通常仍可编辑和发送。放开写入可能覆盖另一版稿；应保原文件并提供明确重读。**缩小** | `native/gpui/src/backend_drafts.rs:547–602,669–745,943–996` |
| A17 | 撤销 unknown 建 RewindDraft 持续冻结；transaction_pending 遍历所有 source | 原编辑器冻结；另会话媒体／模式／部分导航也被挡 | 原恢复数据与新编辑可分开，提供放弃／采用选择；跨 source 门可限域。**优先缩小** | `native/gpui/src/backend_drafts.rs:297–408,589–602`；`native/gpui/src/backend_workspace/rewind_recovery.rs:129–180`；`native/gpui/src/backend_workspace.rs:677–679` |
| A18 | 阅读初读失败进入 ReadGate::Failed；同 scope refresh 保留 Failed | 该阅读位置 capture/save 停止；切 scope 可新读，无同 scope 明确重读 | 明确重读可恢复；直接用默认位置保存会覆写旧阅读位置。**缩小** | `native/gpui/src/backend_reading.rs:180–235,279–299` |
| A19 | 草稿目录超过 128 页／4096 行，或一次分页错误，消费 Snapshot 后停止 | 当前 DraftCatalog 无 restart API，tick 不再继续；需上层重建 | 可以取消人为总量 cap，并提供局部重试。**优先简化** | `native/gpui/src/draft_catalog.rs:14–16,31–42,93–110,131–152` |
| A20 | F12 任一已知字段／schema／读取错误阻整份 Store；close 拒绝锁 unknown；旧 source 比较也会持续失败 | 保存禁用，无公开重读解锁；部分壁纸采用受影响 | 有效字段可继续采用，坏源保留；来源比较需允许明确重读，避免默认覆盖。**缩小** | `native/gpui/src/system/ui_preferences.rs:50–67,120–136,186–221,292–330` |
| A21 | 附件／引用 FD close 拒绝登记未知句柄 | 后续附件／引用服务拒绝，shutdown 报未知；无 Store 内复位 | 普通已完成错误与真实 pending 分开；原句柄可单独观察。**优先缩小** | `src/host/native/media/attachments.ts:51–63,139–157,326–329`；`src/host/native/media/text-references.ts:56–63,106–109,227–229` |
| A22 | @ 候选 Git helper 拒绝或缺收尾 receipt，锁存 unknownClose | 候选服务后续请求拒绝；无普通恢复 | 普通失败可当次结束；原 child/stdio 未收口另持有。**缩小** | `src/host/native/media/references.ts:39–47,89–133` |
| A23 | picker 平台已返回错误／丢响应统一 Unknown，仍 `is_busy=true` | 后续选文件／目录被挡，finish Err 还进入 A07 | Future 已 Ready 的普通错误可结束本次；真正 Pending 另保原 Future。**优先去失败后忙碌** | `native/gpui/src/system/file_picker.rs:62–81,106–163`；`native/gpui-linux/src/linux/platform.rs:797–814` |
| A24 | 通知 runner rejection 或无 receipt 且未证明未执行，转永不完成 Promise | 后续通知拒绝，Node shutdown 等 pending；有 receipt 的普通失败已释放 | 移除人为永久等待，原 helper 状态单独记录。**优先缩小** | `src/host/native/system/notifications.ts:97–143`；`src/host/agent-service.ts:881–888` |
| A25 | 插件 dispatch 后非 ClosedPluginCliFailure 一律 unknown | 后续全部插件变更停用；普通已 close CLI 错误可重试 | 同步未执行错误可当次结束，实际包管理 Promise 另持有。**缩小** | `src/host/native/business/plugins.ts:193–245`；`src/main/plugin-manager.ts:468–499` |
| A26 | 能力 runtime 替换调用后，后续模型／名称／回读等任意异常都 quarantine | backend/cwd/sessionPath 隔离，并参与全局历史门 | 把已完成替换与显示／偏好验证错误分开；保替换原 Promise。**优先缩小** | `src/main/agent/agent-bridge.ts:1125–1281`；特别 `:1273–1279` |
| A27 | capabilityControl 已调用后，仅认可特定负回执，其余拒绝推 quarantine | 多条能力／新会话／输入入口受影响；缺收据无普通重选解除 | 普通 setter 拒绝可结束当次；真实替换／close 未知另处理。**缩小** | `src/main/agent/agent-bridge.ts:1003–1011,1033–1063,4527,4670–4693` |
| A28 | MCP shutdown 抛错／拒绝锁 failed，旧 barrier 阻新 runtime | 同 runtime host 后续替换；failed 与 reject operation 无复位 | 失败 MCP 可独立保留，避免挡整个 runtime；新旧连接并存需明确归属。**缩小** | `src/main/agent/native-extensions.ts:252–287,300–324`；`src/main/agent/runtime-host.ts:107–110` |
| A29 | MCP 状态 handler Pending，显示超时／shutdown仍保 busy | 同 host 后续状态读取跨 runtime 被挡；原 handler settle 才释放 | 可取消显示等待而保原调用，并允许缓存读取；直接重读会叠加底层查询。**待定** | `src/main/agent/mcp-status-observer.ts:35–43,91–110,125–132` |
| A30 | 已完成工具回执 SQLite 查询／归档／rollback 故障阻新来源 | 来源采用、私有提问／用量归并受影响；部分故障锁存 | 可仅降级相关展示，执行授权和一次计费另保；删去重会重复消费。**缩小** | `src/main/agent/agent-bridge.ts:441–475,2617–2646,2701–2711`；`src/main/agent/completed-tool-receipts.ts:12–31`；`src/main/agent/tool-receipt-archive.ts:28–40,66–83` |
| A31 | 复制／分叉发布失败保 fact，并连带隔离源路径 | 源与已分配子路径 quarantine；无普通失败解除 | 源未改动时可继续用源；不完整子文件单独处理。**缩小** | `src/main/agent/session-publication.ts:55–84,115–203`；`src/main/agent/agent-bridge.ts:5280–5342` |
| A32 | 导出缺明确负回执标记 sessionCommandFilesUnknown | 结束后主要挡后续导出；执行期间还占全局历史门 | 仅限制实际 scratch writer，保可恢复文件；重复导出需新目标。**缩小** | `src/main/agent/agent-bridge.ts:7627–7662`；`src/main/agent/agent-bridge/session-commands.ts:93–152` |
| A33 | Auth 坏／旧／不匹配快照进入 UNKNOWN，并隐藏输入／部分动作 | 认证 UI 局部；有效手动读取可清 UNKNOWN，原 operation 保留 | 普通错误可允许明确重选；旧挑战和凭据目标仍需关联。**缩小** | `native/gpui/src/backend_auth.rs:175–184,441–461,521–599` |
| A34 | 生图 begin/chunk/commit 交付断线时跳过 reject；retired catch 永久 await | 当前生图回调、imagePending 及 SDK 工具等待 | 失败可返回，同时保已发生费用、已保存文件和交付失败事实；零自动重发。**优先缩小** | `src/host/policy-pipe.ts:323–339,359–362` |
| A35 | 历史 writer 停止前置设置 historyMutation；5秒UI等待超时或原退出屏障失败设置historyStopFailed与cwd/path隔离 | 目标后台事件/派发/路径复开受阻，隔离又参与其他全局门；原退出屏障后来成功可清所属记录，屏障已拒绝则保失败收据 | 展示超时与真实进程/stdio pending分开，隔离限具体writer，避免扩散到别的cwd。**缩小** | `src/main/agent/agent-bridge.ts:488–490,3878,4645–4751`；`src/main/process-exit.ts:51–140` |

### A03 的实际事件分类

当前恢复域为 1/2/4/8；下列五种实际 publish 的通道返回 domain 0：

| 通道 | producer／恢复能力 |
|---|---|
| `pion:git-snapshot` | `src/main/git-service.ts:474–478` → `src/host/agent-service.ts:314–315`；冲突写还有 `:549–553`。已有 snapshot 读取 |
| `pion:verification-runs` | `src/main/verification.ts:766–769`；已有 `verification.list/detail` |
| `pion:verification-log` | `src/main/verification.ts:654–668`；run 中保有限 outputTail，完整 chunk 序列无同等恢复保证 |
| `pion:native-generated-image` | `src/host/native/media/generated-image-service.ts:182–208` → `src/host/agent-service.ts:584`；已有 `generated.list`，见 `:1030–1037` |
| `pion:native-clipboard` | `src/host/native/system/clipboard.ts:99` → `src/host/agent-service.ts:463–465`；一次性系统写入意图，保 typed ACK 关系 |

`_pionToolSummary`／`_pionToolOutput` 是载荷字段，实际 live 外层走 `pion:agent-event`（domain 1），历史走请求响应；没有独立 domain-0 通道。把 domain 0 全称作“关键不可重建”过于笼统，应按此表重新决定。

## B．正常操作之间的宽准入／串行门（17 项）

| ID | 机制／触发与范围 | 解除／删除影响；建议 | 源码位置 |
|---|---|---|---|
| B01 | `assertHistoryAvailable` 汇总能力应用、导出、迁移、Git、删除、撤销全局状态；另一会话 Send/打开也检查 | 原标记释放；可改为目标／资源级冲突。**优先限域** | `src/main/agent/agent-bridge.ts:1606–1616,4833` |
| B02 | Git、分支删除、提供商变更要求所有 retained backend 空闲；提供商变更还停止全部 backend | 所有队列／审批／运行／未知清除；改为目标 cwd/provider 冲突范围。**优先限域** | `src/main/agent/agent-bridge.ts:1585–1601,5456–5482,7161–7183` |
| B03 | Native conversation 的 sending/aborting/externalMutation/discarded 共用连接门，旧目标 cleanup 挡新目标 | 原 Promise settle；可让无关目标独立，保同目标实际冲突。**限域** | `src/host/native/conversation/conversation.ts:85–109,273,295,437,466–489` |
| B04 | Rust runtime RPC 跨选择串行；任意 Abort pending 挡另一选择 Stop | 匹配响应／明确未派发／Closed；单删 UI 门仍可能被 Node 共槽拒绝，须两层一起决定。**限域** | `native/gpui/src/backend_chat.rs:509–560,1368–1373,1442–1446` |
| B05 | 工作台/Git纯切换与模式/YOLO复用草稿 RPC、命令、媒体、审批、模型等组合 busy 门 | 各事务结束；纯导航可停驻原 editor，接管内容另核。**优先缩小** | `native/gpui/src/backend_workspace/workbench_navigation.rs:70–125,145–201`；`native/gpui/src/backend_workspace.rs:671–679` |
| B06 | 媒体、引用、rich paste 与发送互相挡；任意 source draft transaction 可挡当前媒体 | 原媒体/事务结束；同稿版本冲突保留，无关会话门可去。**限域** | `native/gpui/src/backend_workspace/composer_media.rs:33–56,193–198,313–323`；`native/gpui/src/backend_workspace.rs:385–415` |
| B07 | 实际 marked text、`saw_preedit` 最近组合 latch、搜索 draining、picker busy 挡导航／提交 | 组合/原 Future结束；latch可能额外吞首击。删 latch 与删实际 IME检查应分开。**缩小** | `native/gpui/src/composer_view.rs:459–464,2159–2180`；`native/gpui/src/composer_view/model_search.rs:125–168` |
| B08 | 隐藏/失焦/drag/focus trap/弹层/动效/裁剪/按压代际 gate | 当前资格恢复或重新按；旧位置命中与失焦首击、整段动效禁点是不同取舍。**后两项待定** | `native/gpui/src/composer_view.rs:645–676,2130–2184`；`native/gpui/src/sidebar/project.rs:165–201`；`native/gpui/src/sidebar/session_list.rs:115–142` |
| B09 | 菜单要求 organizer/目录/选择就绪；跨会话写先 Select 再执行，失焦/来源变化退休 | 读取/选择结束或重开菜单；可对真实行目标直接操作，少改变当前会话。**缩小** | `native/gpui/src/sidebar/session_menu.rs:113–180,214–229`；`native/gpui/src/backend_workspace/session_menu.rs:39–91,106–165` |
| B10 | 模型/思考真实单槽，保最后明确目标；冷目录只读 | 原 setter settle，普通失败可重选；并发 setter 要另定最后选择采用规则。**建议保单槽，浏览门独立** | `native/gpui/src/backend_models.rs:594–674,889–983,1047–1117` |
| B11 | BackendPool 容量＋所有 key 启动共一 Promise 链 | 有可淘汰项／原启动结束；可用容量 reservation 代替跨项目串行。**缩小** | `src/main/agent/backend-pool.ts:63–118` |
| B12 | FIFO 等所属 settled 和真实 prompt/steer/control/checkpoint；准备读取失败停一次自动派发 | 新可靠事件或明确输入重进；全删可能重复派发／忙循环。**保实际在途，恢复入口可简化** | `src/main/agent/agent-bridge.ts:3447–3571,4080–4115` |
| B13 | Stop 先读 Native State，Bridge 内再读 session info，读错便未调用 abort | 当前请求失败释放，可再次 Stop；捕获 backend/client 后可减少 metadata 依赖。**优先简化** | `src/host/native/conversation/conversation.ts:432–460`；`src/main/agent/agent-bridge.ts:5120–5166` |
| B14 | effect Take 要求源空稿、目标无缓存稿，再精确 Take/ACK | 满足条件后采用；纯切换可与预填分开，删防覆盖会覆盖用户稿。**接管保留，导航拆开** | `native/gpui/src/session_takeover.rs:20–60`；`native/gpui/src/backend_workspace/workbench_navigation.rs:98–125` |
| B15 | 历史请求/投影单槽、根 ticket/分支/索引来源、index_attempt 与 source_refresh 门 | 当前收口、显式重读或换源；删关联会让旧正文覆盖当前，文本坏条可局部降级。**限域** | `native/gpui/src/backend_chat/history_live.rs:581–583,717–734,908–962`；`native/gpui/src/history_index.rs:119–205`；`native/gpui/src/history_browser.rs:238–271` |
| B16 | Settings PanelReadQueue 最新计划等待旧 flight；当前计划某步失败清剩余 reads | 明确 restart；可独立继续其他读取，仍拒旧结果覆盖 dirty表单。**缩小失败范围** | `native/gpui/src/business_wire.rs:18–43,61–93` |
| B17 | 业务 registry 同 lane 单槽、intent 高水位、完成后 publication guard | 实际 Promise settle；新更高 revision 可执行，完成写可能因显示退休返回失败。**读写拆槽／保成功事实** | `src/host/native/business/registry.ts:46–65,74–153`；`src/host/agent-service.ts:972–1005` |

## C．授权、归属、写入一致性与产品规则（20 项）

| ID | 机制／触发与范围 | 解除／删除影响；建议 | 源码位置 |
|---|---|---|---|
| C01 | deny/ask/allow，YOLO仍执行deny；等待授权期间策略重查 | 改策略／当次授权；删除会改变用户已配置权限。**建议保留，可另选产品语义** | `src/main/agent/agent-bridge.ts:2051–2158,2250–2252` |
| C02 | 敏感/工作区外路径、网络、MCP/不透明工具启发式分类；风险项只许单次 | 当次允许；删分类减少弹窗也扩大长期 allow。**启发式逐类决定** | `src/main/tool-permissions.ts:46–65,730–733,856–875` |
| C03 | 常规模式下 Codemode 额外模型费用逐次确认（YOLO沿C01）；附加8次模型调用/5分钟等预算 | 单次授权／新调用；删后脚本模型用量扩大。**确认、调用数、期限分别决定** | `src/main/tool-permissions.ts:775–776,853–875`；`src/main/agent/native-extensions.ts:10–13,85–145` |
| C04 | Plan白名单只核真实内置只读工具；mode/YOLO写绑定活动backend | 退出plan或当前目标重新动作；删后plan执行范围改变。**建议保产品模式，减重复检查** | `src/main/agent/plan-mode.ts:55–83`；`src/main/agent/capability-policy.ts:151–164`；`src/host/native/business/capabilities.ts:81–94` |
| C05 | capability/defaultTools执行ceiling；子代理仅父级可见内置编码工具，无插件递归；兄弟写共享槽 | 改配置／新runtime；删后关闭项能重新暴露，子代理执行范围扩大。**执行范围与串行宽度分别决定** | `src/main/agent/native-extensions.ts:180–244`；`src/main/agent/capability-policy.ts:148–179`；`src/main/agent/subagents.ts:249–368` |
| C06 | 项目信任及未信任项目资源门；目录扫描只读、不执行包命令 | 明确信任／安装动作；删除会让打开项目或设置触发项目代码/连接。**建议保明确动作** | `src/main/agent/agent-bridge.ts:2443–2478,3282–3287`；`src/main/agent/capability-mcp.ts:66–70`；`src/main/capability-catalogue.ts:137–170` |
| C07 | SDK/凭据根由宿主注入并首次实际使用后固定；缺host不回退 | 新宿主实例；删后profile/认证/会话可能随环境串根。**建议保归属** | `src/main/agent/agent-bridge.ts:781–796,4200`；`src/host/agent-sdk-paths.ts:4–13` |
| C08 | Auth operation/challenge/link对象及一次性回复；缺异步opener连登录起始也拒；本地额外确认 | 当前操作／真实helper结束；缺opener可改手动打开方案，额外确认可另删。**归属保留，前置/确认待定** | `src/host/native/business/auth.ts:81–110,136–166,204–246`；`src/host/native/business/auth-source.ts:49–62`；`native/gpui/src/backend_auth.rs:320,489–500` |
| C09 | 显式只读入口前后端重复拒写，错误模式/clipboard事件可Fault | 换显式交互启动；删除改变只读承诺。**建议保只读语义，复用检查** | `src/host/agent-pipe.ts:411–414`；`src/host/agent-service.ts:122–132,927`；`native/gpui/src/agent_wire.rs:242,759` |
| C10 | backend/client/run/epoch/ticket/generation/选择租约，CAS/revision | 新意图捕获当前来源／明确重读；全删会使A→B→A旧操作作用于新目标。**基本关联保留，重复/失败升级另删** | `src/main/agent/agent-bridge.ts:488–525,3870–3878`；`src/host/native/conversation/conversation.ts:122–164`；`src/main/session-organization.ts:48–56`；`src/main/tool-permissions.ts:391–410` |
| C11 | `/copy`原文hash/字节数、owner/document/ticket、一次ACK槽；丢ACK持续占槽 | 匹配ACK或真实owner close；删等待可继续复制，仍需避免旧事件写错窗口。**基本所属与ACK长期等候分开** | `src/host/native/system/clipboard.ts:67–149`；`native/gpui/src/native_clipboard.rs:37–64,98–106` |
| C12 | 普通附件realpath后nofollow/重复stamp；生图参考拒symlink并多轮路径/FD校验；私有粘贴nonce/seq/权限 | 合法新读取；简化会接纳读取中变化文件。普通附件路径支持与生图严格路径不同。**收敛重复证明** | `src/host/native/media/attachments.ts:111–136,176–201`；`src/host/native/media/text-references.ts:74–101`；`src/main/agent/image-inputs.ts:137–294`；`native/gpui/src/clipboard_transfer.rs:32–75` |
| C13 | 设置先读成功再写；wx临时文件、sync/close后rename，发布成功才改内存 | 修源明确重读；普通已收口失败可重试。删去可留下半截JSON／覆盖坏源。**建议保原子发布，永久锁另见A组** | `src/main/atomic-json-file.ts:6–11,20–50`；`src/main/theme-settings.ts:26–43`；`src/main/app-settings.ts:76–87` |
| C14 | 用量ledger按session/entry/lineage去重；打开概览完整collect；删除/迁移/撤销前capture | 采集完成；删前置可继续业务但可能失去未采集来源。**撤销依赖优先另定，去重保留** | `src/main/usage-ledger.ts:82–194,289–357,590–643`；`src/main/agent/agent-bridge.ts:5789,5835,5974,6251` |
| C15 | Git status/root/stamp/snapshot/digest/行块预览凭证、一次确认 | 重读预览；删后操作可能应用到已变化文件。**破坏性写保目标，stage类全仓依赖可缩** | `src/host/native/business/git.ts:109–189`；`native/gpui/src/workbench/git/mod.rs:414–505` |
| C16 | Worktree删除要求merged、唯一登记、含ignored的clean、身份稳定；重命名也要求clean | 清理/完成Git操作；删删除条件可能丢文件/提交。**删除与重命名分开决定** | `src/main/git/branch-delete.ts:125–199`；`src/host/native/business/git.ts:171–177`；`src/host/native/business/worktree-helper.ts:212` |
| C17 | 插件联网仅明确refresh；安装/移除prepare→一次apply、第三方代码确认 | 用户明确动作；删后可直接执行包代码。**联网、安装动作与二次确认分别决定** | `src/host/native/business/plugins.ts:89–95,166–168,193–233` |
| C18 | SDK第四私有pipe、权限intent与参数hash/descriptor/执行lease复核；SDK布局不合失败 | 匹配真实execute结束或实际进程退出；删后授权参数与执行参数绑定减弱。**保执行授权，减私有布局耦合** | `src/host/policy-client.ts:9–26`；`src/host/policy-pipe.ts:249–256,398–401`；`src/main/agent/permission-runtime.ts:21–49,102–191` |
| C19 | 私有工具根/父/backend/run来源、用量单次消费、同名内置来源、敏感工具摘要过滤 | 当前合法回执／符合投影字段；删去重会重复用量，删过滤扩大私有数据展示。**来源/计费/摘要正则分别决定** | `src/main/agent/agent-bridge.ts:2617–2646,3902–3911,4144–4155`；`src/host/native/conversation/tool-summary.ts:11–13,66–115,175–219` |
| C20 | Markdown文本化、无凭据HTTP(S)链接、私有推理opaque、认证/secret导航过滤 | 换合法内容；删后可扩大协议链接、外部渲染及私有内容显示。**产品展示规则待定** | `native/gpui/src/native_markdown_blocks.rs:13–24,72–94,143–191`；`native/gpui/src/history_projection.rs:94–101,433–437`；`native/gpui/src/pending_navigation.rs:24–69` |

## D．格式、容量、参数及系统资源（17 项）

| ID | 机制／触发与范围 | 解除／删除影响；建议 | 源码位置 |
|---|---|---|---|
| D01 | G1单帧1MiB、深度64/32768节点、输入批量/缓冲限制；普通28/总32请求槽 | 当次拒绝或接收端Fault；数据缩小/原请求结束。Rust控制预留当前与Node分类有差异。**数值可调，局部错误升级另拆** | `native/gpui/src/agent_wire.rs:16,184–235,697–750`；`native/gpui/src/agent_client.rs:113–129`；`src/host/agent-pipe.ts:18–37,415–419` |
| D02 | 4MiB在途输出总预算，失败/停止回执与512B hint预留；先缩旧读/可选图片，关键事件回收未写普通事件序槽 | write回调回收；全删会让读挤掉答复/停止并积累内存。**预算与额度待定，保局部恢复** | `src/host/agent-pipe.ts:19–37,101–192,238–354` |
| D03 | 附件8MiB/32项/24MiB/8组；引用1MiB/32项/24MiB/8组；粘贴文件32项 | 移除/分批；删后增加内存与编码占用。**总量和单份/组数分别决定** | `src/host/native/media/attachments.ts:69–77,151–160,225–238`；`src/host/native/media/text-references.ts:67–71,154–167`；`native/gpui/src/clipboard_attachment.rs:11–17` |
| D04 | 缩略图512边/96KiB、规范base64、RGBA8静态PNG、CRC/chunk重复完整性校验 | 新合法预览；只影响缩略图，原附件另走发送。**decoder/预算与重复PNG证明分开** | `src/host/native/media/attachment-preview.ts:31–47`；`src/host/native/media/attachment-preview-codec.ts:19–31`；`native/gpui/src/private_preview.rs:7–9,38–137` |
| D05 | 预览helper单槽、空环境、Linux资源限制、12秒kill、child/多stdio/写回调全收尾、stderr即失败 | 实际回调到齐；删重复条件减少卡等待，提前放弃实际child可能留进程。**stderr即失败及冗余屏障优先决定** | `src/host/native/media/jpeg-preview-worker.ts:35–67,81–118`；`native/gpui/src/jpeg_preview_worker.rs:19–21` |
| D06 | SVG禁脚本/外部资源/复杂CSS和超支持SMIL；1MiB/1600×900及节点/深度/轨道预算 | 修改SVG重应用；扩支持需实际renderer支持。**产品能力/预算待定** | `native/gpui/src/svg_source.rs:5–29`；`native/gpui/src/dot_background.rs:101–139`；`native/gpui/src/dot_background/svg_animation.rs:8–16,66–148,194–295` |
| D07 | 背景位图PNG/JPEG、64MiB、8192边、1600万像素；附件格式识别白名单 | 换文件；删限制后codec/解码资源仍有边界。**格式与资源额度分开** | `native/gpui/src/background_image.rs:11–31`；`native/gpui/src/image_attachment.rs:3–20` |
| D08 | 私有文本超过16KiB转分块，32KiB块上限、opaque收据/顺序/完成ID；拒外部直接Text* | 合法原始正文/新transfer；删后可能接纳错序正文或外部伪造内部receipt。**协议结构保留，重复校验可减** | `native/gpui/src/text_transport.rs:5–26,56–59,79–106` |
| D09 | 模型目录每页1–32、双游标/snapshot精确对应；冷目录只读、精确模型无静默回退；部分设置结果严格等于提交值 | 新有效目录/选择；全删可混页或落错模型；SDK合法clamp可直接采用。**严格回显/重复可用性预读可缩** | `native/gpui/src/settings/models.rs:94–155,268–312,472–497`；`src/main/agent/subagents.ts:265–275` |
| D10 | 提问1–300分钟/null、子代理并发/轮次/结果值域、provider ID/URL/模型字段上限；非法值禁提交 | 修正输入；放宽仍可能被后端SDK拒绝。**产品参数逐项决定，前后端统一** | `native/gpui/src/settings/capabilities.rs:319–328,515–559`；`native/gpui/src/settings/models.rs:47–56,416–422`；`native/gpui/src/settings/models/provider_form.rs:5–10,36–47,76–80` |
| D11 | PTY惰性加载；显式私有root做manifest/ABI/hash验证且首次错误缓存；每窗8活PTY/8退出快照、256KiB/128段输出 | 新退出腾槽，私有loader失败缺普通重试；默认路线直接惰性node-pty。**ABI、失败缓存、配额分别决定** | `src/host/native/system/node-pty-loader.mjs:19–29,80–101,140–199`；`src/main/terminal-service.ts:18–34,66,120–180,238–296` |
| D12 | 普通外链仅无凭据HTTP(S)/8KiB、显式激活、一个helper、30秒期限；通知来源/期限限制 | 原helper settle后释放；删scheme/激活门可由旧事件打开其他程序。**URL、单槽、时限分别决定** | `src/host/native/system/system-url.ts:21–59`；`src/shared/external-link.ts:1–11`；`src/host/native/system/notifications.ts:76–95` |
| D13 | GPU图像checked1GiB、三源atlas16MiB、可选resolve cache32MiB | 降尺寸/显式scale或少层；去预算可转成OOM/设备错误。**额度可调，失败范围见A05** | `native/raytrace/src/renderer.rs:1123,1513,1553`；`native/raytrace/src/renderer_transcript.rs:222–238`；`native/ui/src/replay_atlas.rs:4–16`；`native/gpui/src/glass_window/graphics_frame.rs:103–144` |
| D14 | 256玻璃描述符/8字mask/固定ABI、最多三replay源、Frost mip上限6 | 可见项/布局回范围；单删host cap会撞shader/缓冲布局。**容量需整链修改** | `native/raytrace/src/chat_glass.rs:5,93`；`native/raytrace/src/lens_preview.rs:27,173–176,221`；`native/gpui-wgpu/src/frame_underlay.rs:61` |
| D15 | 设备能力/尺寸/256MiB实例缓冲、有限数/合法clip、BVH深64/leaf4/索引覆盖检查 | 合法输入/设备；删后可能传播NaN、越索引或晚期WGPU验证错误。**数学正确性与人为额度分开** | `native/raytrace/src/renderer.rs:1515–1550`；`native/raytrace/src/scene.rs:518–598`；`native/raytrace/src/gpu_types.rs:10`；`native/gpui-wgpu/src/wgpu_renderer.rs:22,1655,2667` |
| D16 | renderScale0.25–1、F12值域/目标/布尔检查；环境flags非法值直接启动失败 | 修正配置；可改宽松解析/警告，仍需保显式0与继承/reset语义。**值域与启动失败分别决定** | `native/raytrace/src/control_spec.rs:31`；`native/raytrace/src/appearance.rs:69–75`；`native/raytrace/src/preferences.rs:9–20`；`native/gpui/src/main.rs:208–225` |
| D17 | 暂停/失焦/隐藏/减少动效冻结；SVG单worker；缓存按device/输入失效、灯失属退休 | 可见活动/新有效输入后继续；删失效会显示旧内容，删后台冻结主要增加开销。**功能失效与节能调度分开** | `native/gpui/src/glass_window/frame_clock.rs:91–95,135–147,206–237`；`native/gpui/src/glass_window/graphics_frame.rs:103–173`；`native/raytrace/src/renderer_transcript.rs:119` |

## E．启动、独立端口、迁移与安装工具（8 项）

| ID | 生效入口与机制 | 解除／删除影响；建议 | 源码位置 |
|---|---|---|---|
| E01 | 默认开发业务：SDK支持版本与精确补丁内容预检；MCP解析器另钉版本 | 兼容SDK/修补后启动；去精确验证可用未知修改版，第四pipe功能还需保留。**版本/内容检查与实际接线分开** | `scripts/dev-native.mjs:124–178`；`scripts/apply-sdk-patches.mjs:10–61`；`src/main/agent/capability-mcp.ts:25–32,66–100` |
| E02 | 开发cache私有0700目录/owner/inode/祖先权限/依赖链接/hash、源码边界、spawn前再次核输入/binary | cache miss一般正常重建；去重复检查减少启动拒绝，也可能用陈旧/替换产物。**多轮stamp可简化** | `scripts/native-dev-cache.mjs:122–181,287–344`；`scripts/native-dev-runtime.mjs:99–106,197–213`；`scripts/dev-native.mjs:215–272` |
| E03 | 原生入口缺失即停；Rust+Node双就绪才spawn；完整首帧present后才pump业务 | 补齐构件/首帧成功；提前pump改变启动并发，恢复旧前端会改变当前产品路线。**分别决定** | `dev.sh:117–125`；`scripts/dev-native.mjs:194–225`；`native/gpui/src/glass_window/startup.rs:9–29` |
| E04 | 独立Profile/诊断端口：显式根、非TTY、精确握手JSON、5秒期限、schema/16KiB帧 | 重启该端口；Profile期限覆盖加载阶段，诊断精确字节拒绝可宽松。**独立工具，容错待定** | `src/host/profile-sidecar.ts:8–12`；`src/host/profile-pipe.ts:8,20–25,48–113`；`src/host/dev-sidecar.mjs:11–23,43–55` |
| E05 | 显式离线迁移：ProfileWriter marker存在即拒；失败release缓存拒绝，任意lock/tmp命名可阻源扫描 | 正常释放自有marker；无自动接管失败marker。**文件名启发式与失败锁存优先决定** | `src/host/profile-writer.ts:28–49,68–103`；`src/host/native/migration/data-migration.ts:137–140` |
| E06 | 显式离线迁移：根/alias/重叠、全新目录、备份/逐文件hash/plan确认、无覆盖发布；FD失败锁整个实例 | 选新目录/新计划；uncertainty无复位，保marker；放宽目标改变保源/合并语义。**普通错误锁存与保源策略分开** | `scripts/native-data-migration.mjs:6–27,65–69`；`src/host/native/migration/data-migration.ts:77–106,150–199,290,343–415,510–511` |
| E07 | 显式安装维护：prefix锁、close/清理未知令installer poisoned，拒后续维护 | 正常核身份删自有锁；poisoned无复位，锁可能跨进程保留。**普通拒绝整实例升级可缩** | `scripts/native-install.mjs:34–46,108–129,204–235` |
| E08 | 候选安装/启动：manifest/hash/树/平台/许可和probe证据；env白名单/env-i；非零退出也记unknown | 补证据或新合格候选；全部close到齐仍可返回unknown。release:blocked是发行标签，本身未禁止合格候选启动。**试跑前置证据、失败/未完成分类、发行标记分别决定** | `scripts/native-package.mjs:119–140,272–296,347–395`；`scripts/native-install.mjs:25–31,132–135`；`scripts/native-launch.mjs:18–39,87–120`；`scripts/native-license.mjs:58,169` |

## F．ComputerUse 实验路径（6 项）

本次在当前 GPUI `src/host/agent-service.ts` 未发现其日常装配。该家族有显式开发启用前提；这里的锁和预算先与普通会话问题分开决定。

| ID | 机制／触发与范围 | 解除／删除影响；建议 | 源码位置 |
|---|---|---|---|
| F01 | 开发开关/host显式配置、capture/input/DMA-BUF各自启用；默认关闭 | 明确装配/配置；删后实验能力进入更多入口。**启用范围产品决定** | `src/main/agent/agent-bridge.ts:1358–1359,4207–4208`；`src/main/agent/runtime-host.ts:211`；`src/main/computer-use/wayland-driver.ts:28–75` |
| F02 | 捕获/控制/display独立许可、真实owner/选源/目标匹配、用户Portal选择；Agent observe重复授权 | 新明确scope授权；删后旧或其他目标可接收捕获/输入。**许可产品决定** | `src/main/computer-use/service.ts:116–164,202–228,278–315`；`src/main/agent/computer-use.ts:126–131,165–175,205–216` |
| F03 | 截图历史taint、指定物理Codex路线、每次stream/自动auth外发gate、撤权watch精确ACK | 原调用+unwatch ACK收口；删后历史图可能随后续模型/压缩继续外发。**taint、路线、ACK长期等待分开** | `src/main/agent/computer-use-model-gate.ts:65–97,124–209,355–394`；`src/main/agent/computer-use-bridge.ts:491–518` |
| F04 | control账户marker排他，已有/坏marker都阻；无按PID/年龄自动清理 | 正常实例释放；失败可能跨进程保留；删后可并发控制桌面。**排他与崩溃恢复分别决定** | `src/main/computer-use/coordination.ts:117–121,163–247` |
| F05 | 格式/尺寸/帧次数/字节/时间/输入动作预算、先扣不退、单用新鲜帧、撤权后拒交付 | 新明确scope/有效新帧；删后可扩大资源用量及旧帧动作。**额度与鲜帧要求分别决定** | `src/main/computer-use/service.ts:98–105,278–315,410`；`src/main/computer-use/wayland-driver.ts:49–75` |
| F06 | Portal/PipeWire/helper/stdio/统计/输入释放/marker全收尾；借用GPU完成未知永久park worker保buffer | 原真实收口成功才释放；park无自动解除；删后可退出，但未知GPU任务与借用buffer回收需重新设计。**正常收尾与永久park分开** | `src/main/computer-use/service.ts:346–399`；`src/main/computer-use/helper-client.ts:218–242`；`native/computer-use/src/gpu_readback.rs:604–610`；`native/computer-use/src/capture.rs:48–52,263–283` |

## 已退出的旧措施，勿重复当作现存项

1. 普通 RPC 显示投影／普通拥塞直接 retire：当前已改请求级失败，或保 controls 的 metadata-only；`src/host/agent-pipe.ts:238–306,425–450`。
2. AgentEvent/State/权限/提问/Auth 事件失败直接 retire：已接恢复hint；剩余缺口见 A03。
3. Send unknown 的额外原生 Admission 长期锁、Resume/Stop普通失败按路径锁：匹配响应先释放，保稿及错误。见 `native/gpui/src/backend_chat.rs:1442–1446,2035–2043`、`native/gpui/src/backend_chat/runtime_state.rs:43–76`。
4. 草稿首读或保存成功作为编辑／发送前置：普通入口已退出，journal事务/撤销恢复仍有 A16/A17。
5. 普通模型动作跟随流式、命令、审批全面禁用：已独立；剩余真实模型单槽见 B10。
6. 普通 State 读错清空同源已核运行事实：当前保旧live；`native/gpui/src/backend_chat/runtime_state.rs:14–20`。
7. 普通阅读保存失败永久锁后续保存：当前只当次 SaveFailed；初读失败仍有 A18。
8. 普通 JSON 队列错误后永久拒绝：当前只有显式closeUnknown锁存；`src/main/atomic-json-file.ts:6–11`。
9. Verification普通保存失败永久锁：当前已按当次失败；初读失败仍有 A12。
10. 插件正常已关闭CLI失败永久锁：当前归failed并清mutation；unknown分类仍有 A25。
11. 复制/分叉后的用量采集、模型偏好错误破坏副本成功：当前warning；发布过程隔离仍有 A31。
12. Native原生未消费的AgentTree/RunCheckpoint/RunTelemetry转发：当前已移除，Store事实及AgentEvent保持。
13. 旧 `/agents` 隔离工作流、YOLO额外启用确认、旧重物理Full/Coarse/快磨砂分支：已退出当前入口。

## 优先决策顺序（意见）

1. **第一批：普通错误升级整连接／全局永久门。** A01、A03、A08、A09、A10、A11、A14。
2. **第二批：已返回失败被人为延长为忙碌／永不完成。** A19、A21、A23、A24、A26–A28、A34。
3. **第三批：无关操作互相阻挡。** B01–B07、B09、B11、B13、B16–B17。
4. **第四批：局部存储和恢复入口。** A12–A13、A16–A18、A20、A22、A25、A29–A33。
5. **另外决定：产品权限、并发配额、格式与实验能力。** C–F 分组。它们与上述长期锁的解除互相独立。

可按 ID 指定，例如“先处理 A01/A03/A08，C01/C06 保持”；每项落地时再明确删除的分支、保留的实际在途对象和失败后行为。本清单本身没有批准任何生产修改。

## 核查深度与缺口

- 静态读到了 Node主pipe/owner/registry、Rust owner/wire/主要workspace、Bridge/SDK组合、存储/Git/插件、系统媒体、生图/Cua、渲染/启动/显式维护工具的相关入口和失败分支。目录做了文件枚举及关键词定位，随后逐段阅读关键控制流。
- 父任务额外复核 A08/A10/A11/A14/A23/A24，校正了“所有get均拒绝”“所有通知错误均永久等待”“所有字段必然永久不变”等过强概括。当前表述按这些边界收敛。
- 未逐行穷尽全部设置/主题控件、所有业务DTO与低层解析器、全部shader/图片codec、SDK RPC内部、外部插件、所有平台驱动/Portal细节、候选维护全部分支。部分失败的上层传播仅追到直接owner，具体运行频率尚无本轮实证。
- 某些独立旧库（例如 `native/gpui/src/system/receipts.rs` 的close_unknown）只发现导出/测试，未确认当前窗口消费者，暂未与活跃日常措施合并。当前树未找到 `cua-mcp-transport*`；跨树CodeGraph出现的该文件已排除。
- 原事故具体触发包仍缺现场证据。此清单说明现存机制及静态后果，不将其中任意一项冒认为原事故唯一诱因。
