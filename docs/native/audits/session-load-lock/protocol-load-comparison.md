# 会话加载：协议与跨域调度独立对照

集成接续：下文保本分域阶段收据；协议编码／让行、Rust 索引门／轨道意图、空闲刷新与空模式重选接续已集中核验。授权大会话副本、最终测试及当前边界见[集中记录](../../history/gpui-session-load-performance-recovery.md)。

## 范围

- 当前基线 `6d2f28a1`；清理前 `42742fa5`；主要差异来自 `4a535ebc`。
- 只读生产源码与旧 Git 对象；新增两个独占合成回归文件及本报告。未更改生产实现。
- 使用 mock 服务和内存 G1 字节流，以及 Rust 实际 `agent_wire::Session`。无真实 profile、SDK、Agent、认证、GUI、网络或计费操作。
- 本报告覆盖编码、输出排序、聚合解析和实际原票据收口；Reader 的整树工作和 renderer 的实测由其他工作流负责。以下毫秒数是本机单次观察，范围限相应 fixture。

## 已确定的退化点

### 1. 新分块器每个物理帧反复编码约二十次

`src/host/agent-pipe.ts::agentMessageChunks`：每次二分候选执行 `Buffer.from(JSON.stringify({data: json.slice(offset, stop), ...}))`。1 MiB 固定物理帧上每块约二十次大串转义、分配和 UTF-8 编码，选定后再编码一次。

实测全 ASCII JSON，实际生产导出 `agentResponseChunks`：

| 原文本 | 逻辑字节 | 物理帧 | stringify 次数 | stringify 累计字符 | 分块编码 ms | 初始 stringify ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 MiB | 1,048,632 | 2 | 30 | 20,974,406 | 11.66 | 0.86 |
| 4 MiB | 4,194,360 | 5 | 94 | 83,893,934 | 40.97 | 5.19 |
| 8 MiB | 8,388,664 | 9 | 179 | 167,787,043 | 73.00 | 3.64 |

累计编码量约为逻辑长度的 **20 倍**。这里是固定物理帧大小下的高常数线性开销，未发现该函数随完整会话长度平方增长的证据。各轮独立调用还会重复承担该开销。

旧版本没有 ResponseChunk/EventChunk，也没有这段二分编码。旧显示字段及普通投影曾裁剪为较小载荷；本轮移除裁剪后，大字段完整经过此新路径。此处建议保持完整数据，只改分块算法：单次扫描精确累计 JSON 转义/UTF-8 字节，确定边界后仅编码一次；沿原 1 MiB G1 物理帧与 Unicode 边界。无需恢复软件配额或期限。

### 2. 大事件独占 FIFO，已完成的索引仍排在整条事件之后

`agent-pipe.ts::queueEvent` 把整个事件生成器放进一个 `OutputItem`；`writeInOrder` 在该 item 内循环所有物理帧，并逐次等真实 writer callback。后续 `session.history.index`、State、Resume 或其他响应共享同一 `tail`。

实际内存管道 fixture：先发布 4 MiB 合成状态事件，在首块 writer callback 持有期间派发一个小回包（内容为合成 index；请求方法用 `control.status`，输出排队路径相同）：

- 服务实际调用一次，`11.93 ms` 时已完成派发。
- `12.34 ms` 释放首块真实 callback；释放前服务已返回，小回包尚未进入 `output.write`。
- 大事件末块 callback 在 `37.24 ms` 完成。
- 小回包在 `37.26 ms` 才进入 `output.write`。
- 原小请求实际成功，正常 `stopped`，server Promise 已完成；mock `shutdown` 被原实现调用两次，`retire` 四次，未冒称单次调用或实际进程退出。

旧版本也共用 FIFO，但每个 item 对应一个小物理帧；新版本一个 item 可承载任意大的逻辑事件。大事件的队头影响已显著扩大，当前没有 historyIndex 优先调度。

最小建议：让已就绪的响应能在大事件物理片段之间进入写槽，后继事件仍保持事件逻辑顺序；保原每片实际 callback 和末片 publication 收据。现有 response-chunk 路径已逐片入槽，可复用其思路；直接把后继事件插入未完成事件之间会影响事件 sequence，应保其顺序。

Rust fixture 已证实当前 Session 支持“事件首块 → 完整响应各块 → 事件末块”：原响应 ticket 正常结算，事件继续正常采用，无需协议字段变更。

### 3. Rust 新增普通回包无条件深拷贝

`native/gpui/src/text_transport.rs::Transport::receive` 新增错误映射包装：

```rust
let mut original = self.pending.get(&response.id).map(|transfer| {
    transfer.download.clone().unwrap_or_else(|| Response { ...response.clone() })
}).unwrap_or_else(|| response.clone());
match self.receive_inner(wire, response) { ... }
```

普通 State/Resume/其他回包即使完全未参与 textTransport，也先 `response.clone()`；`serde_json::Value` 连同大字符串和子树一起复制，然后在成功路径丢弃备用 original。旧版本直接检查 pending/download，普通回包直接 move 返回。

执行点在 guardian，随后才向 UI owner 发布。私有 `history_pending` 的 HistoryPage/HistoryIndex 回复在 guardian 中提前返回，绕过此包装；普通 State/Resume 仍受影响。

最小建议：普通无 pending 且无 download 的回包沿旧路径 move 返回；只在真正文本传输需恢复原请求的分支准备错误回包，避免为无关成功回包复制整个 Value。此项完全沿原请求结算语义。

## Rust 聚合与调度核对

`agent_wire.rs::Session::receive_value` 用 `String::push_str` 累积片段，末片 `parse_logical_json` 后才发 `Incoming::Response/Event`。片段阶段保原 pending。代码没有逐块重新解析整个已接收前缀，字符串扩容也走标准摊销增长。

实际 Rust Session，物理片段准备在计时外；900,000 ASCII 字符/片：

| 文本 | 片数 | 前置各片 receive ms | 末片 receive（含整条 JSON 解析）ms |
| --- | ---: | ---: | ---: |
| 1 MiB | 2 | 1.51 | 2.32 |
| 4 MiB | 5 | 6.73 | 8.14 |
| 8 MiB | 10 | 14.18 | 14.51 |

三组均核实际 `connection_epoch=17`、`ticket=91`、原 request id；末片前 pending=1，末片后 pending=0。没有原票据错丢或有效片段造成永远 pending 的复现。

Node fixture 的 8 MiB 物理 JSON.parse 为 6.46 ms，join 为 0.80 ms，完整 JSON.parse 为 1.68 ms；这些是 JS 对照阶段，Rust 数据以上表为准。

`agent_client.rs::supervise` 在 guardian 解析；HistoryPage/Index 私有 reply 直接唤醒后台读取。正常 Domain/owner 回包则通过原 `sync_channel(8)` 发布，队列满会阻 guardian，间接反压 stdout。此容量和阻塞路径在旧版本已存在，差异是当前逻辑对象可大幅增大；没有发现新加的窗口线程等待 pipe mutex。

`backend_chat/history_transport.rs` 相对 `42742fa5` 无变更：Context → 完整早期轻索引 → 完整正文仍串行，Index 直到全部分页聚齐才发布。慢索引会推迟后续正文；一次大 Context 逻辑回包也必须等其末块后才启动 index read。协议物理分块本身没有提供更早的 Context/landmark 采用。

## 跳转条可见且停用：协议边界

`history_rail.rs` 绘制和点击资格分开：`interactive = effect_visible && !projection.busy && !source_pending`，按钮 `.disabled(projection.busy || source_pending)`。因此可见轨道仍可能等待后端完整采用/源定位资格。

本轮未复现有效 G1 reply 错丢造成该状态。协议慢编码和 FIFO 等待会拉长实际 pending；具体 busy/SourcePending 来源交由 UI 采用门任务继续定位。保留现有真实 owner 核验，修复应针对多余等待与错误停用来源。

## 验证与文件

- `tests/unit/host/core/host-protocol-load-comparison.test.ts`：两个定向 fixture 通过。命令：`./node_modules/.bin/vitest run tests/unit/host/core/host-protocol-load-comparison.test.ts --silent=false`。
- `native/gpui/tests/protocol_load_comparison.rs`：一个 wire-only fixture 通过，含三档大小及 event/response 交错。
- Rust 命令：`CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home RUSTUP_HOME=$HOME/.rustup CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target cargo test --offline --manifest-path native/gpui/Cargo.toml --test protocol_load_comparison -- --nocapture`。
- 首次 Rust 使用默认缓存报缺 `gpui-pre`，切至项目已有明确缓存后执行；未安装依赖或联网。最初两个新 fixture 分别修正了 mock shutdown 次数断言和 Session ready 模式，以上收据来自修正后的执行。
- 未执行全仓检查、真实业务/GUI、实机会话加载对比；未把本次合成吞吐当作真实旧/新会话总加载倍数。
