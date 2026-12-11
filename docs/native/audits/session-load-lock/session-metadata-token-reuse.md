# 会话元数据与 Token 同次扫描复用

## 接续范围

接续 A/D 已落在工作树的 Discovery、列表缓存和 Token 缓存简化，保留其他并行改动。本轮只修改四个所属生产文件、同域新增 helper、直接测试和本报告。

## 实现

- `session-metadata-projection.ts` 抽出原 `MetadataLine` 和物理行扫描器，Discovery 与独立 Token 标量读取共用。64 KiB 分块，长行只在完整行到达时拼接一次；工具／图片正文先跳过，再选择性解码字段。无正文来源 hash、完整 JSON.parse 或整树关系校验。
- 投影增加 SDK `usage.totalTokens`、assistant 的 provider/api/responseId、toolResult 的 toolCallId。累计 assistant、独立 usage、toolResult、compaction、branch_summary 五类真实报告值；entry ID 和显式 response/tool ID 去重。独立 usage 保独立；缺失／非法标量、相同身份冲突或总数溢出留 `undefined`，保留真实零。
- `SessionDiscovery` 在原 metadata 文件遍历中顺带累计 `SessionMeta.totalTokens`。Token 未知仅影响可选字段，count/name/clock/preview 和 widget 边界保持原路径。无结尾换行的可读元数据仍显示，Token 保未知。
- `SessionListCache` 跳过同次 load 已带 totalTokens 的行（含 0），仅为未知行安排原补齐读取。全量已有总数时省去整个补齐批次。
- 独立 `SessionTokenCache` 继续提供可选标量回落。成功快照比较已解析的 FS 实例；默认 FS 与注入 FS 均可命中。warm 只做一次普通路径 stamp，无重开／正文读取。sidebar stamp 使用 dev/ino/size/mtimeNs/ctimeNs 的普通组合，账本原 stamp 算法保持。
- 原容量行为沿 A/D：仅淘汰 idle hints，活跃读取保 owner，新 cwd/path 继续进入。未增加 quota、deadline、latch 或额外重发。

## 账本隔离与生产接缝

`readSessionUsageSnapshot` 继续进入原完整账本解析：真实 entry/event 去重、内容 digest、file hash、完整 usage/cost 与来源／树检查、坏源失败、前后 FD／路径检查和实际 close 保留。

本轮账本可达接缝：共享 caller 字段捕获放宽侧栏 ID schema 后，账本入口显式执行原有 identity 条件；底层 FS 生命周期 helper 只泛型化返回类型；原 ledger 入口固定使用原 localFilesystem。侧栏从共享重解析入口退出，使用共用 MetadataLine 的窄标量入口。原账本解析循环及 receipt 生成维持接续快照语义。

账本定向回归覆盖 receipt/digest 与 fork 重链稳定、五类 usage、重复 native events、冲突／坏源、增长／替换／修改、完整 close 与 closeUnknown。之前只断言 total 的坏源用例现同时明确断言 ledger 拒绝；侧栏额外的 display/tree/attribution 限制退出单独断言，避免把已删限制重新写回生产。

## 实际 FS 收口交接

新增 `SessionDiscovery.drain()`、`SessionListCache.drain()`、`SessionTokenCache.drain()`，等待捕获的实际 scan/read/finally/close；列表 drain 也等待已安排后续补齐。退订 stream 后的后台 scan 仍由 Discovery 持有，错误观察 catch 仅防未处理拒绝，实际收口沿 drain。

**父／B 接线项**：NodeCatalog 退休准入后调用所属 Discovery.drain；Bridge／列表 owner 若持有补齐工作，可调用对应 cache.drain。此报告及本子任务未修改这些 owner 文件。

## 已执行验证

- `npx --no-install vitest run tests/unit/sessions/session-discovery.test.ts tests/unit/sessions/session-token-cache.test.ts tests/unit/sessions/session-token-total.test.ts tests/unit/sessions/session-list-cache.test.ts tests/unit/sessions/session-usage-close-unknown.test.ts --reporter=dot`
  - 5 文件通过，110 passed / 1 skipped。skip 为接续测试原保留项。
  - 新增合成 244 MiB 单行工具正文：完整扫描一次，五类 usage 与重复 entry／response 累计 150；原 count、名称、时钟和 Unicode 预览正确；列表补齐 reader 调用为零。warm 再读取仅一次 stat，文件 open 为零。
  - 新增混合已知／零／未知行：只读取未知项，drain 等实际异步读取；退订 stream 后 Discovery.drain 等剩余 scan。
  - 默认 FS cache 的 warm 读取明确校验无额外 open；ledger 与显式 uncached total 仍独立重读。
- `npx --no-install tsc --noEmit -p tsconfig.node.json` 通过。
- `npx --no-install tsc --noEmit -p tsconfig.test.json` 通过。
- 所属静态 diff whitespace 检查通过。

未运行真实资料、GUI、SDK Agent、Auth、网络、安装、构建或提交。合成窗口外文件仅测试临时目录，测试后清理。244 MiB 为本地合成 IO 收据，真实列表端到端速度另由父任务验证。

## 文档同步交接

已复核 `AGENTS.md` 第 203 行及 `docs/feature-contracts.md` 的 metadata／Token／排序约束。它们仍含 no-follow、前后验证、先基础后补齐等旧描述；父任务统一更新为本轮同次 metadata 标量及 ledger 独立契约，避免本子任务越过独占文件范围。
