# Bridge、发布与回执收尾

本轮按原 inventory 和 cleanup-status 复核全部 20 个指派 ID，包含原标记已清、权限保留及基础的混合分支。保留已有工作树成果；未修改共享台账、AGENTS 或其他代理文件。

## 逐 ID 结果

| ID | 本轮删除／精确保留依据 | 回归／核对 |
|---|---|---|
| A08 | Native 文件事务普通错误仅结束本次；source/stage FD 和其原 close Promise 留原事务。删除返回错误导致的 source/target 路径 quarantine；两个 FD 均尝试各自原 close。真实旧 writer 仍归其进程屏障。所有 ledger capture 普通错误转 warning。 | ledger bridge、publication；静态核对 native finally 释放预留 |
| A26 | 复核现存 catch：普通 metadata／偏好失败沿本次结束；仅显式 closeUnknown 持原 backend。能力调度删除其他会话操作、全池启动及其他 backend apply 的广域前置；apply 仍核本 backend 的真实空闲与执行来源。 | provider、cleanup；apply 分支静态核对 |
| A27 | setter 普通拒绝保原当次结果；显式 closeUnknown 才保其原 runtime。模型 setter 删除重复 getState 身份预读与二次字符串额度。 | cleanup、provider；控制 lease 静态核对 |
| A30 | Bridge 为每个真实 client/scope 保完整 seen ID。SQLite lookup／事务失败降为本来源内存去重，后续新来源照常准入；删除 512 来源硬拒。已消费 ID 持续拒重放，活动依赖原闭包保留。 | 新 cleanup 的 lookup／transaction 故障、700 ID 与重复 ID；completed receipts |
| A31 | 删除发布后的两次重复 verify 与已发布 source 重核。真实 published 文件在后续 sync／close 失败时仍返回已创建路径，附 warning，durability 仍保持未知；原 FD／Promise／临时路径留 publication fact。删除源路径及子路径的普通失败 quarantine。原 no-replace 发布、首次真实内容和 lineage、UI 归属保留。published 回调自身失败和退休 UI 继续拒绝采用，零重复 committed 调用。 | publication；真实临时文件上的目录 sync 故障注入 |
| A32 | exportHtml 已返回拒绝直接结束当次，删除额外 Unknown 分类；新显式导出使用新 scratch。移除全局会话操作／启动／队列／运行空闲门，真实同 backend 导出 Promise 保原槽，其他 host 操作可继续；SDK agent_start 正常接入。删除 HTML 全树 100000 项前置。 | slash-command bridge 的 pending writer、重试、scope/client/SDK identity、agent_start 与大树 |
| A35 | 已 settle 的 stop 错误，如原 child 已 exit 且全部 stdio.closed，释放原 backend；真实未退出 child 或原 RPC 仍保所属资源。createBackend 删除同 cwd 的 startup/capability quarantine 宽门，仅原 key／sessionPath 保真实 writer 冲突。底层 child 迟到关闭的接续见下方精确交接。 | 新 cleanup 的已闭／未闭 child 对照；源码核对 |
| B01 | 公共 assertHistoryAvailable 仅保宿主关闭。额外删除 native command 的全局 export／migration／revert 特判，以及 native source／rewind／compact 对无关 starts 和会话操作计数的前置。真实 backend/client/selection 与本对象 pending 保留。 | slash-command bridge、ledger bridge；静态调用核对 |
| B02 | provider credential mutation 删除全 backend 空闲前置；只退休缓存 provider 精确匹配且实际空闲的 runtime，运行中和其他 provider 保留，认证操作自身串行仍在；零隐式新建 backend。分支删除只核目标 cwd 的后台／权限／提问／启动，省去其他 cwd 的 canonical 扫描；删除对全部历史的 revision 失效，目标 cwd 本身保启动／打开冲突。 | 新 cleanup 的 alpha/beta、idle/busy runtime；provider；分支源码静态核对 |
| B11 | 同 key 的真实 start Promise 去重保留；启动删除等待无关 backend 驱逐，独立 key 直接并行。显式 LRU evictOldest API 保留，已无启动准入调用。增加 start 的真实 cwd 关联供分支删除查询。 | backend-pool |
| B12 | FIFO 保所属 agent_settled、真实 prompt／steer／control／checkpoint Promise、单项派发和明确恢复；删除 provider 认证和 export 对 FIFO 的宽阻断。没有新增自动重发。 | 原 FIFO 关键分支静态核对；slash-command pending export |
| C01 | deny／ask／allow、YOLO 仍核 deny，真实审批／执行 lease 完整保留。上述额度和普通错误清理均未借权限名义保留。 | authorizePolicyExecution 及授权路径静态核对；未重新运行全权限矩阵 |
| C04 | plan 只读 builtin 来源和实际执行工具范围保留；普通模型控制省重复 metadata，原 mode/backend 归属持续有效。 | mode/控制调用静态核对 |
| C05 | defaultTools、执行 ceiling 和父级真实能力来源保留；没有放开子代理递归或被禁工具。跨 backend 调度和 receipts 数量硬拒独立删除。 | 执行 source／ceiling 调用静态核对 |
| C06 | getProjectTrust、NativeGit deny/trust 及明确执行动作保留；provider 读／配置无需等待其他项目的 runtime 空闲。 | provider、NativeGit 静态核对 |
| C07 | 首次固定 SDK 根和 host 注入保留。没有默认根、凭据迁移或新增 SDK 启动。 | sdkPaths／host 接线静态核对 |
| C10 | backend/client/run、真实 source、generation、selection、revision、CAS 保留。移除本地 model/source/command/queue/branch identity 的人工字符数门；原 NUL／路径类型和关联仍在。正常 send 优先使用仍归原 client 的 SessionInfo 快照，模型写不重复 getState。 | slash-command bridge、cleanup；source 与 send 静态核对 |
| C14 | delete／migration／rewind 等待已准入的真实 capture Promise，返回普通失败后继续明确业务；Native 沿原 hooks.warning，legacy 删除／迁移沿 status.error 提示。UsageLedger 的 session/entry/lineage 去重、旧账本、坏源错误、真实 FS pending 全部保留，零费用重放。ledger 内部无需另改。 | ledger bridge 的 pending capture、reject 后 unlink、来源不串选；publication |
| C18 | 第四 pipe、参数授权、实际 execute lease 和现有固定 SDK 适配保留。未将本地硬配额当作执行许可。 | permission/runtime pipe 接口及 Bridge 调用静态核对 |
| C19 | 删除 secret/path/credential/shell 正则、路径后缀／目录范围过滤、正文 scanLimit、仅单段输出规则、details 白名单／截断拒显、2 KiB／24 行预览裁剪及 512 live summary 熔断。仅实际普通工具、私有来源、redacted/binary 标记、真实 join 和单次费用归属保留；ANSI 正常显示规整保留。另删除 Bridge 队列取回的 PNG/JPEG 白名单、32 图／24 MiB 门。 | native-tool-summary、cleanup、completed receipts |

`completed-tool-receipts.ts` 的实际活动依赖闭包及归档成功后回收保持；`tool-receipt-archive.ts` 的故障仅影响其 SQLite 对象，Bridge 已接完整内存去重，故障持续期间仍接纳新工具来源。两文件原有当前成果未重写。`usage-ledger.ts` 的串行 collection 和 receipt 去重是实际账本事务，普通失败未扩散至业务；本轮改的是全部破坏性业务调用点。

## 父级精确接续

1. **`src/main/process-exit.ts::stopCapturedProcess`**：当前 `onError=reject` 和 `client.stop().catch(reject)` 会立即退出 finally 并拆掉原 child 的 exit/close listeners，随后 child 真关闭也无法完成原 barrier。需要将 SDK stop 普通拒绝与真实 child exit／全部 stdio close 分开：保原 child 的监听至真实结束，记录普通 stop error，实际完成后让 `stopWithProcessExitBarrier` 收口；真实未 exit 的 Child 持原 Promise，零 stop 重发。Bridge 已覆盖“拒绝收口时 child 已闭”的释放；这一底层迟到路径请父级接原共享 helper，避免在 Bridge 复制另一套进程屏障。
2. **`src/main/agent/slash-command-files.ts`**：仍有 `SESSION_COMMAND_EXPORT_MAX_BYTES=32 MiB`、`EXPORT_MAX_ENTRIES=100000`、`EXPORT_MAX_LINE_BYTES=1 MiB`、复制／changelog 小门，以及原暂存文件身份／同步／close 实现。Bridge／session-commands 已退出返回错误隔离与 100000 HTML 前置；完整移除导出的人为容量需在该共享 helper 删除上述拒门，同时保原 scratch、no-replace 和真实 FD/Promise。该文件未获本子任务写权限。
3. **`src/shared/desktop-protocol/native-tool-summary.ts`**：`NATIVE_TOOL_OUTPUT_BYTES=2048`、`NATIVE_TOOL_OUTPUT_LINES=24` 及“1–128”注释已与生产者脱钩；父级可清未使用导出及旧注释。Rust 当前 `history_projection.rs::tool_detail` 已直接采用完整 host 文本，本轮读取到的实现无该预览小门。
4. 长期合同需要父级将本报告的新语义同步到共享台账／AGENTS／feature-contracts；本子任务按文件权限保留这些共享文件。

## 实际验证

- 8 个隔离 unit 文件、137 项全部通过。命令及结果：`/tmp/final-bridge-tests-final.log`。
- 包含故障注入、独立临时文件、公开 SessionManager 文件夹具；无 RuntimeFactory／RpcClient 启动、Auth 服务实际调用、提供商请求、网络、Git 写、用户 profile、GUI 或安装。
- 初轮旧“失败永久隔离／全后台空闲／预览小门”断言按本次批准语义更新；已退役 ComputerUse 的 receipt 夹具退出，普通依赖闭包继续覆盖。
- 精确文件 `git diff --check` 通过。未运行全仓类型检查、构建或 GUI 验证。原工作树其他修改保持原样。
