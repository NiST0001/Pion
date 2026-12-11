# Node 会话加载与轻索引对照

集成接续：下文保本分域阶段收据；协议编码／让行、Rust 索引门／轨道意图、空闲刷新与空模式重选接续已集中核验。授权大会话副本、最终测试及当前边界见[集中记录](../../history/gpui-session-load-performance-recovery.md)。

## 范围与结论

比较 `42742fa5`（清理前）、`4a535ebc`（清理后）、`6d2f28a1`（本轮起点）和本次 Node 修改。旧源码只读从 Git 对象提取到 `/tmp/pion-node-load-performance/`，工作树和依赖保持原位。`4a → 6d` 在本次负责的四个 history 文件中无变化。

**同一 36k 合成分支，包含实际 SDK compaction 投影：清理后的 Full 准备加实际 chunk 编码从约 408 ms 增到 1998 ms，本次回到 407 ms。** 新版仍传完整工具预览：64.15 MB；旧版为 45.19 MB。该结果覆盖 Node CPU 路径，窗口、磁盘、Bridge 恢复及真实管道等待另计。

定位到两项具体开销：

1. Full 装页只计入消息骨架，完整工具输出在装页后追加。普通页由约 1 MiB 膨胀到约 1.5 MiB，反复进入 `agentMessageChunks`；该生成器对每一块二分试装，反复 `JSON.stringify`。36k 普通夹具：44 个逻辑页变成 87 个物理 chunk，**chunk 编码独占 1464 ms**。
2. Index 从整个候选集合开始做通用显示投影与 JSON 编码，超帧后折半重做。36k 首次会重复处理 9000、4500、2250 个锚点。首帧比旧版明显更迟；完整索引总时间差较小，因为旧版的软件预算导致大量小页。

已修：Full 按完整工具预览的真实 JSON 字节装页，预览序列化结果同时用于装页和发布；Index 对 Reader 已白名单化的字段逐项编码、一次装入物理帧。完整正文、工具预览、锚点、源身份与 final-write 基线保持，超大单行继续走原逻辑 response chunks。

## 可复现夹具与边界

- Node `v26.15.0`；复用现有 `esbuild`、`vitest`，无安装及联网。
- 每组 3 次独立 Reader，以下取中位数；同一进程含首次 JIT 和后续运行，绝对值存在波动。
- 每组 12,000 或 36,000 条消息，另有 2 条真实形状的 `compaction`。按 `user → assistant toolCall → toolResult → assistant text` 循环；普通文本 2048 字符。compaction 具有真实 `firstKeptEntryId`、`tokensBefore`、摘要和父链。
- `contextEntries` 直接调用本机已安装 SDK 的纯 `buildContextEntries(entries, leafId, byId)`，保留真实压缩排序；未手工模拟压缩结果。消息、摘要与输出全为本地合成文本。
- `snapshotMs` 只计入私有 membership 数组构造/冻结及 SDK `buildContextEntries`；现有 SDK `byId` 预先建立。未测 `SessionManager.open`、磁盘解析和 Bridge 的 snapshot factory。
- Reader 使用公开 `page/index` 和注入私有 source；用方法包装记录实际调用数与耗时。未创建 Agent、访问用户 profile/session/auth、启动 GUI 或发提供商请求。
- `large` 变体仅将倒数第二条工具结果替换为 8 MiB 文本，其余完全相同。
- 主夹具与原始 JSONL：`/tmp/pion-node-load-performance/bench-template.ts`、`{revision}-{12000,36000}-{regular,large}.jsonl`；每个 revision 目录有编译入口与 `.mjs`。
- `full-chunk-bench.ts` 额外调用当前真实 `agentResponseChunks`，只对超过 1 MiB 的 Full 响应完整消费生成器。无 OS writer/backpressure；Full 总时间包括 Reader、响应 Buffer 和物理 chunk 编码。

## 普通夹具：Reader 独立阶段

单位 ms；Index 是 Context 已返回后的独立调用，Full 是 Index 读完后继续同一冻结快照。Full 首页包含完整指纹与派生准备；Full 全部含所有后继页。各阶段非累计时刻。

|版本|消息数|快照|Context|Index 首帧|Index 全部|Full 首页|Full 全部|暖 Index 首帧|
|---|---:|---:|---:|---:|---:|---:|---:|---:|
|42742fa5|12k|1.43|10.74|19.25|32.36|64.17|149.56|0.25|
|4a535ebc|12k|1.53|10.02|27.97|27.97|59.90|134.61|4.32|
|6d2f28a1|12k|1.71|12.52|32.86|32.86|61.04|149.39|4.86|
|本次|12k|1.65|10.13|18.29|18.29|54.99|137.22|1.12|
|42742fa5|36k|6.23|16.32|59.05|103.74|172.72|424.49|0.19|
|4a535ebc|36k|6.04|12.06|94.35|104.94|176.08|445.01|3.72|
|6d2f28a1|36k|7.20|11.28|98.33|109.43|173.19|432.70|3.69|
|本次|36k|6.86|19.03|63.54|78.72|169.63|439.57|1.84|

- 12k Index 共 3000 个用户锚点：旧版 33 页，6d 和本次均 1 页。
- 36k Index 共 9000 个用户锚点：旧版 141 页/首帧 64 项，6d 为 4 页/首帧 2250 项，本次为 3 页/首帧 3481 项。全部锚点保持。
- 本次 36k Index 首帧较 6d 减少约 35%，暖读减少约 50%。旧版更小的首帧及更多的小页应与完整耗时一并看。
- Full 指纹属于真正的完整分支工作：36k 第三次运行，旧版约 167 ms、6d 约 154 ms。其遍历在 Context 返回后开始，每个冻结快照实际派生一次；多次 `derive/displayBranch/ancestry` 方法调用复用已缓存结果。

## Full 加实际物理 chunk 编码：直接复现回退

单位 ms；bytes 为逻辑响应正文 JSON 合计，不含物理 chunk 的 JSON 外壳。新增页数会增加少量重复元数据。

|36k 夹具|版本|逻辑页|物理帧/chunk|逻辑 bytes|chunk CPU|Full 总 CPU|
|---|---|---:|---:|---:|---:|---:|
|普通|42742fa5|44|44|45,188,798|0.02|408.45|
|普通|6d2f28a1|44|87|64,142,798|1463.71|1998.31|
|普通|本次|62|62|64,150,316|0.02|407.29|
|8 MiB 工具结果|42742fa5|44|44|45,188,798|0.02|406.34|
|8 MiB 工具结果|6d2f28a1|44|95|72,529,358|1632.04|2219.92|
|8 MiB 工具结果|本次|64|72|72,537,714|172.33|614.82|

旧版 large 数据与普通数据相同，来自旧版工具预览裁减；本次保留完整大字段。普通页通过正确计费省去大批逻辑 chunk，巨大单行依旧完整分块。

## Context、Index 顺序与剩余热点

1. **Context 前的 Reader 调用**：四个版本、两种规模均为 `snapshot ×1 → projectRange ×1 → contextTools ×1`。此时 `fingerprints/ancestry/derive/displayBranch/contextById` 调用均为零。没有在 Reader 首显前扫描完整分支并做指纹的证据。
2. **source 次数**：Context 后 1 次，Index 与全部 Full 完成后仍为 1 次；随后一次暖 Context 根读取累计为 2 次。Index/续页复用冻结快照，未额外调用 source。此结论限 Reader seam，Bridge 的实际 getter/snapshot 生命周期由父任务继续核查。
3. **Context 仍可能大于单物理帧**：`contextTools` 在预览尾窗装页后补充工具输出。普通 36k Context 为 1,509,326 bytes；large 为 9,895,886 bytes。6d 实际 chunk 编码分别约 37.52 ms/2 块和 218.87 ms/10 块。Rust 若等 Context 完整接收再发 Index，这些时间自然计入 Index 最早可请求时刻。本次保留该路径与完整输出，未擅自改变预览内容/来源或增加额度。
4. **Reader 无统一 Full/Index FIFO**：另测先派 Full 第一续页再并发派 Index；36k 6d Index 首帧 114.65 ms，独立为 98.33 ms，表现为同事件循环 CPU 竞争。Index 在 Full 全分支完成前返回；pipe writer 的实际 FIFO/backpressure由父任务联查。
5. `agentMessageChunks` 对单块进行二分 JSON 试装，超大单行/Context 仍会支付重复编码成本。该函数在本次文件责任范围之外；已给出真实生成器 CPU 数据，供父任务选择后续最小修复。文件差异/图片后附收据沿原路径，本次 Full 计费修复集中于已知完整工具预览。
6. 本次 Node 修改解决明确可复现的 CPU 回退，窗口输入锁、索引点击资格与真实用户事故触发包继续由 Rust/Bridge 分支核查。

## 修改与验证

修改文件：

- `src/host/native/conversation/history-encoding.ts`：完整工具输出预编码并计入装页；Reader 轻索引按已投影字段一次精确编码。
- `src/host/native/conversation/history-reader.ts`：使用一次装页后的 Index 数量与同快照 chunk hint，省去全量投影/折半重试。
- `tests/unit/host/native/native-history-transfer.test.ts`：多字节索引仅编码一次、实际帧大小及原对象/JSON一致；完整工具预览装页、全条目/输出保留与末块写成功后的基线复用。

先失败后通过：

- Index 回归在旧实现报 `registerEncodedHistoryIndex` 调用 2 次，改后通过。日志 `index-before.log`、`index-after.log`。
- Full 回归在旧实现实际帧为 2,041,072 bytes，超出 1,048,576 物理帧；改后逐页物理帧内装入，全部 480 行与 160 个完整预览保持，暖基线仍复用。日志 `body-packing-before.log`、`transfer-final.log`。
- 最终 transfer + redaction：44 项通过，含已有超大行逻辑 chunk、私有显示与 actual-last-write 基线用例。
- 另外运行 reader/transfer/redaction 合计 119 项时，117 项通过、2 项失败；两项仍要求旧字段裁减/超大消息占位。已将 **6d 原源与原测试**只读提取到 `/tmp` 再单独运行，复现完全相同的两项失败，属于本次前已有的陈旧期望：`charges the clipped G1 projection…`、`keeps an oversized message metadata slot…`。未用恢复裁减来迁就测试。日志 `node-regression.log`、`inherited-failures-6d.log`。
- 本次定向文件 `git diff --check` 已过；未跑全仓类型检查、全仓测试、GUI、真实资料/认证/提供商请求。
