# 大事件最终接线

## 已接齐

- `src/host/agent-pipe.ts`：复用 response-chunk 的实际 JSON／UTF-8／escaped 字节试装，新增私有 event-chunk。accept 的 `eventChunks:true` 独立于已有 `responseChunks:true`；旧 client 继续接原单帧事件，超物理能力的 clipboard 走原明确未派发错误。
- 每个物理 JSON payload ≤ 1 MiB，保 G1 的四字节长度。`eventSequence` 绑定原 event sequence，fragment `sequence` 从 0 连续增长，`done` 仅终块。完整逻辑 JSON 无重复 1 MiB 上限、无新增软件 quota。
- 同一逻辑事件占原 writer 一个 FIFO 槽，每块实际 `output.write` callback 后才生成／写下一块；后继事件和 response 排在完整事件之后。失败沿原 transport owner 收口，无重复发布／重发。原单帧 callback、Context／Index／Full 与 history baseline 终块发布路径保留。
- `src/shared/desktop-protocol/agent.ts` 定义私有 `AgentEventChunk`。
- `native/gpui/src/agent_wire.rs`：新 Rust 主动声明 eventChunks；按原 event sequence 暂存并串接完整 JSON，终块走 logical JSON parser，再沿既有 Event 的 channel／sequence／clipboard receipt 校验，最终返回原 `Incoming::Event`。中间块只返回 `EventChunk`，请求 ticket／pending 保持。
- `native/gpui/src/agent_client.rs`：中间 EventChunk 与 ResponseChunk 共用静默接收 arm，无 UI 事件、Fault 或请求释放；完整事件继续走既有 guardian／owner 及 clipboard armed context。ACK 沿原 id／epoch／ticket，未增加系统写入入口。
- Rust `opaque_ids` 删除 32 项限制，保真实 UUID／prefix／去重。`reference_path` 对齐 shared Linux 项目相对路径：接纳超旧字符数、Unicode、冒号、反斜杠、换行与 `.git`；保 NUL、空值、绝对路径及空／`.`／`..` 分段格式约束。`final-c-d-recheck.md` 对应旧待办已更新。

## 已执行

Node mock 定向：

```sh
./node_modules/.bin/vitest run \
  tests/unit/host/core/host-agent-event-chunks.test.ts \
  tests/unit/host/native/native-large-response.test.ts --maxWorkers=1
```

最终 2 文件／4 用例通过，日志 `/tmp/integration-events-node.log`。包含大 Unicode clipboard 的完整 JSON、逐物理帧尺寸、首块／终块真实 callback 阻塞、后继 event 顺序、请求单次调用、旧 client 兼容，以及既有 8 MiB 历史 Context／Index／Full 与 baseline 终块 callback 验证。

新增 Rust puretests 覆盖完整 2 MiB clipboard（真实 textBytes／SHA256）、EventChunk 中间零发布与 pending 保留、原 sequence 最终采用及 duplicate 拒绝，以及 64 opaque IDs 和 Linux 相对路径。已实际尝试既有离线缓存：

```sh
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home \
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target \
cargo +1.98.1 test --offline --manifest-path native/gpui/Cargo.toml --lib \
  large_event_chunks_restore_clipboard_once_without_releasing_requests -- --test-threads=1
```

Rust 编译停在范围外并行接缝 `history_projection.rs:360`：调用 `project_slots(descriptor, SAFE_INTEGER, SAFE_INTEGER)`，当前 `history_user_images.rs:30` 已改成单参数。该次测试未执行；日志 `/tmp/integration-events-rust.log`。首次未指定缓存的 offline 尝试缺 gpui-pre，随后已复用指定缓存，无联网或安装。

所属文件 `git diff --check` 通过。未完整 build、运行 GUI、启动实际 SDK、访问网络／profile 或操作系统 clipboard。两端 event-chunk 及 client 采用代码均已实现，无新增协议接线待交接。
