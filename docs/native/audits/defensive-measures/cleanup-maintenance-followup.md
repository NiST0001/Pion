# E05 / E06：离线维护接续清理

## 本次实际删除

仅修改 `src/host/profile-writer.ts`、`profile-pipe.ts`、`dev-sidecar.mjs`、`native/migration/data-migration.ts`、`native/migration/migration-usage.ts` 及对应隔离测试。

- 删除源目录顶层任意名字含 `lock` / `.tmp-` 即拒绝的扫描；无关文件原样留存，仅读明确选择的数据文件。
- 删除迁移实例级 `uncertainty` 永久锁。已 settle 的 close / release 错误汇总到本次操作；继续收尾其他实际资源，后续明确操作沿原入口执行。失败的文件 close 无自动重试。
- 删除 `ProfileWriter.assertOwned()` 失败后的永久 poison；release Promise 只在实际未 settle 时复用。已结束的失败允许后续明确 release，标记仍按原路径身份核对；已尝试并结束的 close 不重复调用。
- 删除 usage capture 包装层重复的 `closeUnknown` / 已拒绝 Promise 锁存。继续使用同一 UsageLedger，真实资源状态仍归原 ledger owner；没有自动重建或写入重试。
- 设置域握手在 ACK 成功后结束五秒计时，再等待 Store 加载；慢加载保原 Promise 和断连收尾。
- 诊断 sidecar 将精确 JSON 字符串比较改为 JSON 解析，仅检查 `type` 与 `version`，允许空白、字段顺序和扩展字段。
- 删除 export 整批文件的第二次重复读取、plan 末端重复根/目标存在核验、import 每个 domain 发布前重复重读源和源凭证。
- plan hash 继续绑定所选内容、路径及发布策略；移除预览目录 inode ID 对 hash 的影响。目录 ID 只作预览描述，实际执行使用当次目录检查。

## 保留 / 残余

- 单操作真实 pending、原 Promise 和资源收尾保留；未 settle 的 read/write/sync/close/release 持有原 owner，期间拒重叠操作，drain 等待真实完成。
- 参与式 `.pion-profile-writer.lock` 的 wx 获取与自身标记身份核验保留；已有标记留源。它只协调参与式维护，离线状态由操作者保证。
- 显式独立新 target、无覆盖发布、实际文件快照/源文件与 bundle 校验、已选内容 plan hash、目标目录和发布文件身份、sync/close 事实保持。源文件无自动删除、回滚或补写。
- close 失败仍记录本次 `resourceState: unknown`；已确认 link、目标验证、目录 sync、已发布 domain 与失败原因各保原事实，不用后续成功覆盖。
- usage capture 的实际 ledger、session root 检查与原存储层行为未修改；这些资源自身的失败事实仍可返回给后续明确调用。
- 其余脚本、安装/卸载、协议共享源、共享文档和旧历史证据未修改。E05/E06 更大范围的其他实现未据本次结果宣告清空。

## 实际验证

- 定向 Vitest：`host-profile-writer`、`host-profile-pipe`、`native-data-migration`、`native-migration-usage`，4 文件 / 56 项通过。迁移与账本部分使用内存 IO 或 mock；ProfileWriter / 部分 pipe 测试只用临时 fixture。
- `node --test tests/native/dev-sidecar.test.mjs`：4 项通过，只启动无环境资料的诊断子进程。
- 定向 `git diff --check` 通过。
- 未执行真实迁移、维护、卸载、profile / SDK 资料读取、GUI、联网、认证或构建；未运行全仓检查。
