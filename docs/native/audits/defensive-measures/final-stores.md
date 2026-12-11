# Store 与维护源基础行复核收尾

范围：A11／A12／A13／C10／C13。依据原 inventory 与 `cleanup-status.md`，本次仅修改六个指定 main Store 文件及隔离单测；保留进入本轮前已有改动。未修改 `usage-ledger.ts`、Bridge、host adapter、共享协议、任务或共享账本。

## 逐分支结论

| 分支 | 本次处理与保留事实 |
| --- | --- |
| A11 RunStore | 只读核对：当前 `load()` 在失败后清 `loadPromise`，`loaded` 仍只在成功读取或 ENOENT 后成立。文件在他方范围，本次零修改、零新增运行结论。 |
| A12 Verification 初读 | 沿已有修复：读取／JSON／version／policies 对象／runs 数组及运行 ID 失败保原文件，`loading` 退出供明确 load 重读；成功和 ENOENT 清读取故障。先构建临时 Map，整次采用后再保存恢复状态。 |
| A12 Verification 写入 | 删除 `VerificationStorageWriteError.closeUnknown` 传播与 `queueWrite` 写入 `storageError` 的永久门。已返回写错保当次错误，下次明确保存继续；真实未完成 write Promise 仍占原队尾。读取故障独立保留，修源后明确 load 恢复。 |
| Verification 未知字段 | 顶层扩展单独留存，policy／run 归一化先保原字段，step 原有 spread 保持；恢复保存与策略修改均回写未知字段。version、容器形状、run 必需 ID/cwd/createdAt/steps、重复 ID 继续参与实际解码，避免 Map 覆盖一条真实记录。 |
| A13 Ledger 失败标签 | 删除 `UsageLedgerError` 的 closeUnknown 标签传播及 close 时按标签挑选异常的分叉。实际 close 继续直接 await；返回错误结束当次事务，原未 settle close 继续持原 Promise、锁与事务。 |
| A13 Ledger 读取 | 删除分块读前／读后／路径三份 size/mtime/ctime/inode 对比及累计读长拒门。当前一次 FD stat 确认可读对象为文件，再 `readFile`、严格 UTF-8 decoder、JSON.parse。每次明确事务重读，坏 JSON 保原字节。 |
| A13 Ledger 发布 | 临时独占文件完成 write/sync/close，实际来源 verify 后 rename。rename 返回即形成 result；随后目录 sync／close／清锁失败仅 warning，返回已发布 revision。未 rename 的失败继续失败，原私有临时留存。 |
| A13 Ledger 锁清理 | 删除账本父目录多轮 inode proof；仍核当前 `.lock` 与本事务捕获的 dev/ino 后才 unlink。已返回清理失败仅在下一明确事务尝试所属锁清理，零 change 重放。原锁已消失／被替换时退休旧清理；新事务仍沿真实 wx 结果处理现有锁。 |
| Ledger 数据解码 | 删除 cwd 4096、provider/model 256 字符上限，tool-summary 携 provider/model 的整份拒绝、alias 至少一条门，以及 parentId 必须匹配当前 alias／现有 session 的二次关联拒绝。固定 parentId 独立于路径复用，缺 parent 的显示计算仍归原消费方。 |
| Ledger 保留解码 | version=1、非负安全 revision、日期数值、sessions/aliases/receipts 数组、必需字符串、hash 形态、usage 有限非负数值、source 枚举与 event/eventDigest 成对字段保留；session ID、alias path、同 session receipt entry 重复继续拒绝，关联真实索引及去重。未知字段和旧 checksum 原样留存。`addUsage` 及 revision 的真实数值溢出继续报错。 |
| C10 SessionOrganization CAS | 保 expectedRevision、reorderItems 自带 revision、真实 folder/session ID、同 cwd 父子图及无环关系。它们直接决定修改对象与删除文件夹后内容提升位置。未增加前读或二次来源核验。 |
| C10 磁盘扩展 | Store 将磁盘已知字段投给原 decoder，额外键留在原磁盘快照；更新后按真实 folder ID／cwd+path 合回扩展，返回原 canonical UI 快照。删除／移动的已知字段正常清除，扩展字段完整保留。绕过磁盘 unknown-key 整份拒绝，公共 mutation decoder 保持原接口。 |
| C13 队尾 | `settleJsonQueue` 对任何已 reject 的操作释放队尾，含历史 closeUnknown 标签；原操作错误仍交调用方。pending 操作始终沿原 Promise 保槽，shutdown 仍等待实际队尾。此共享 helper 的行为变化应由父任务同步其他 Store 旧测试与说明。 |
| C13 原子 JSON | JSON.stringify、同目录 wx、write/sync/实际 close、beforePublish、rename 保留；beforePublish 失败无发布，关闭后的 staging 清理错误保当次 AggregateError。独占 open 失败零清理，close 拒绝保私有 staging。 |
| C13 已发布清理 | noReplace 的 link 成功后，unlink staging 错误改为 warning+成功。AppSettings／ThemeSettings／SessionOrganization 删除发布后再次 assertCurrent：已发布设置、主题和原 revision 返回成功，UI 迟到归属继续由调用方处理。发布前 guard 保持。 |
| AppSettings／ThemeSettings 坏源 | AppSettings 仅成功解码或 ENOENT 后置 loaded；失败操作结束后可 load／明确 mutation 重读。Theme 每次 get/set 读取原源，坏 JSON 或主题格式失败保原源，明确修复后可恢复。设置 bool／账期日／session model 必需字段与主题 ID 仍按实际类型解码；AppSettings 顶层及模型扩展原有保留路径保持。 |

## 实际验证

全部为临时目录或内存 IO；无真实 profile／SDK／GUI／network／Auth／build／安装操作。

- 8 个隔离 Store 测试文件：60 项通过。包含原子队尾、pending close、发布后 cleanup warning、AppSettings、主题、SessionOrganization 扩展／CAS／修源、Ledger settled close／清锁／长字段／固定父 ID。
- Verification 定向筛选：8 项通过、20 项跳过。覆盖坏源、修源重读、恢复保存失败显式重试、扩展字段和 tagged settled 写错。未执行该文件的真实运行相关剩余测试。
- `usage-ledger-unlimited.test.ts` 仅选 Store 分支：8 项通过、6 项跳过。覆盖精确锁清理、父目录重复 proof 退出、普通临时 close 错误及后续保存；大容量／采集与真实目录 sync probe 未在本轮执行。
- 指定文件 `git diff --check` 通过。未执行类型检查或构建。

## 修改文件

源码：`src/main/{verification.ts,usage-ledger-store.ts,atomic-json-file.ts,app-settings.ts,theme-settings.ts,session-organization.ts}`。

测试：`tests/unit/settings/{atomic-json-file,app-settings-usage-preference}.test.ts`、`tests/unit/sessions/session-organization-store.test.ts`、`tests/unit/verification/verification.test.ts`、`tests/unit/usage/{usage-ledger-migration-close,usage-ledger-unlimited,usage-ledger-store-final}.test.ts`。

本报告记录指定分支的源码与限定单测收据；其他分组及历史实机／发行收据仍归各自 owner。
