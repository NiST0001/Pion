# 管道大消息编码与响应让行修复

范围：`src/host/agent-pipe.ts` 和 Node 纯 mock 管道测试。Reader、shared、Rust 和真实资料保持原样。

## 修复

- `agentMessageChunks` 按 JSON 字符串转义及 UTF-8 长度线性扫描片界；binding 编码一次、每片 data 编码一次。完整 envelope、递增 sequence 位数、`done:true` 少一个字节均精确计入物理 1 MiB 帧。码点完整，emoji、反斜线、引号、控制字符与 JSON 中孤立 surrogate 保留；未加裁剪、soft quota 或保守余量。
- 复用 `OutputItem` 和原 tail。已就绪的小响应登记可执行写槽，大 event 的物理片实际 callback 收口后处理当前已就绪响应，再继续 event。后继 logical event 仍在 tail 上，event sequence 固定。响应自有 Promise 在自身实际 callback 后结算；tail 仍涵盖所有 logical slot，负责关闭 drain。
- 普通请求失败响应也可让行。握手、stopped、解析/只读/停止拒绝仍沿原控制 FIFO。hint 合并、retiredRead 和最后写入发布沿原实际写点处理。
- 大 response 原来逐片重排 tail；关闭恰逢首片 callback 尚待收口时，stopped 有机会排到后续片前。现复用同一个带 chunks 的 OutputItem 保有完整 logical slot；逐片复核原 publication，末片实际 callback 后发布，关闭随后 drain。保有字节按实际留存的完整 logical payload 计账，零新增额度。

## 先失败回归

修改生产实现前执行 comparison 测试：两项稳定失败。

1. stringify 次数随二分重复编码放大，超过每片一次加一次 binding 的断言。
2. 释放大 event 首片 callback 后，下个输出仍为 event-chunk，已就绪 index 型响应排在末片后。

修复后回归覆盖实际 `session.history.index`、`session.state`、`conversation.resume` 三种请求；都在首片 event 与下一物理片之间写出。event 2 留在 event 1 之后，stopped 留在全部已准入输出之后。

## 同一编码 fixture 前后观测

同一 1/4/8 MiB ASCII logical response fixture；计时从 generator 消费开始，包含分片扫描、编码及内存 G1 frame 构造。毫秒只作本机观察，断言使用计数、帧长与重组内容。

| logical 大小 | 物理片 | 旧 chunk CPU ms | 新 chunk CPU ms | 旧 stringify 次数 | 新次数 | 旧编码字符放大 | 新放大 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 1 MiB | 2 | 11.50 | 4.75 | 30 | 3 | 20.0017× | 1.00005× |
| 4 MiB | 5 | 39.54 | 19.47 | 94 | 6 | 20.0016× | 1.00001× |
| 8 MiB | 9 | 70.59 | 21.73 | 179 | 10 | 20.0016× | 1.00001× |

4 MiB event + 已就绪小 index 型响应的 callback-held fixture：旧响应写于 event 末片之后（event done 48.15 ms，响应 48.19 ms）；新实际 HistoryIndex 响应写于首片之后、末片之前（释放首片 8.58 ms，index 8.62 ms，event done 18.53 ms）。旧记录使用 `control.status` 返回同一 index 型数据，新回归同时使用实际 HistoryIndex/State/Resume 方法；队列阻塞位置由物理 frame 顺序断言，方法解析耗时独立。

## 已执行

- 定向五文件：`host-protocol-load-comparison`、`host-agent-pipe`、`host-agent-pipe-readonly`、`host-agent-event-chunks`、`native-large-response`，25 项通过。
- `host-agent-event-pressure` 定向七项通过：超限旧客户端提示、七域 hint 合并、State 控制回落、IO/坏帧退休、连续 State 失败结算；其余八项未执行。
- comparison 独立复测六项通过：完整 envelope 极限、10→11 sequence 增位、emoji 边界/转义/孤立 surrogate、三种小响应让行。
- mock callback 持槽：history 仍有效/已退休两个分支；callback 前无 publishedLast、持有字节保留，实际收口后正确发布或失败。大 response 首片 callback 持有时发 shutdown，完整 response 在 stopped 之前 drain，最终计账归零。
- `git diff --check` 通过。

未执行完整类型检查、全仓测试、构建、真实 profile/SDK/GUI/Auth/网络或安装。以上为编码与队列位置证据；实窗打开与跳转速度交父任务另验。
