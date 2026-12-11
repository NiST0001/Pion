# Large response 集成交接

## 父级必须先补三处非本 owner 文件

这些位置遵照分工保持未编辑；当前 Rust 集成待前两处落地：

1. `native/gpui/Cargo.toml`：serde_json features 增加 `unbounded_depth`。`agent_wire.rs` 已调用 `disable_recursion_limit()`，逻辑 response 沿原 JSON 访问器校验，无新增深度限额。
2. `native/gpui/src/agent_client.rs`：约 584 行 `match wire.receive(&bytes)` 增加 `Ok(Incoming::ResponseChunk) => {}`。中间块只留在原 pending ID；省去 UI 发布、Fault、display-invalidated 和请求释放。最终块仍返回原 `Incoming::Response`，由原业务路径采用。
3. `src/shared/desktop-protocol/native-text-transport.ts`：`parseDesktopJson(raw, 256 * 1024)` 调至实际 G1 `1024 * 1024`；append 移除 `Buffer.byteLength(p.text, 'utf8') > NATIVE_TEXT_CHUNK_BYTES` 单字段拒门。保原 Unicode／sequence／opaque ID／target。实际 G1 帧沿 pipe 验证。Node 下载已按完整 response JSON 编码长度选 UTF-8 边界。

`tests/unit/host/native/native-text-transport.test.ts` 已增加 600,000-byte append 正例，须随第 3 处一起运行。其余 shared 与 .rs 均原样留给父级。

## 已实现

- `src/host/agent-pipe.ts`：新私有 `response-chunk {id,sequence,done,data}`；data 为完整 response JSON 的有序字符串片段。每帧以实际 JSON 转义后字节数选边界，保 Unicode 标量；1 MiB G1 原上限保留。正常小响应原格式。客户端在 `desktop-accept` 显式带 `responseChunks:true` 才启用；旧客户端保原小响应语义。
- 每块等原 writer 实际 callback 后才排下一块；逻辑响应末块 callback 后才调用 history `publishedLast` 或 catalog publication。中间暂停、写失败和所属退休均沿原 owner；零 SDK／变更重发。
- `native/gpui/src/agent_wire.rs`：按已在途原 ID 独立拼合，核 sequence 和 done/data，最终解析完整 JSON 并核原 kind/id 后走原 response 解码。未知 ID 保原其他 pending；坏块按原 ticket 当次 `invalid-response`。退休清本连接暂存。未增逻辑消息长度、节点、文本或深度软件拒门。
- `history-encoding.ts`：退出旧 nodes／metadata／16 KiB 余量和 frame 内 receipt headroom；正文普通多行按编码字节分页，单行过 frame 保完整并走 response chunks；正文工具预览退出 12 KiB 聚合门，原隐私与已核 receipts 保持。
- `history-reader.ts`：大行退出 `_pion_omitted` 替换；索引按实际 JSON frame 大小分页，默认页取消 4096 项人为目标；Context → Index → Full、原 sourceRevision／snapshot／稳定 ID／索引位置／write-gated baseline 保持。
- `project-catalog.ts`：退出旧节点／metadata／128 KiB／512 项／固定余量分配；按完整 G1 JSON 字节分页，单个超大条目交同一 response chunk 路径。标题退出 160 点截断，原控制字符规范化保持。
- 实际文件为 `text-transport.ts`（请求中的 `text-transfer.ts` 当前未存在）。下载块按完整 response JSON 选最大边界，原 sequence 和 receipt 生命周期保持。
- `src/shared/desktop-protocol/agent.ts` 只新增 `AgentResponseChunk` 私有传输类型，保该文件原有父级修改。

## 真实回归

1. `npx --no-install vitest run tests/unit/host/native/native-large-response.test.ts tests/unit/host/native/native-history-transfer.test.ts tests/unit/host/core/host-agent-pipe.test.ts`：**52 passed**。日志 `/tmp/integration-large-response-node.log`。
   - 新内存 9.1 MB Unicode/转义 user 正文：真实 reader → Context → Index → Full → Node G1 frames → 拼合完整正文；单帧逐一核 ≤1 MiB，保真实 entry ID、索引和请求数。
   - 最终输出 callback 被显式暂停时 baseline 仍未 reusable；callback 收口后才 reusable。
   - 实际 JSON 转义、Unicode 边界、多块 sequence 与完整重组通过。
   - 更新旧截 64 KiB／multipart／metadata index／omit baseline 断言；保原真实历史及媒体证据。
2. `npx --no-install vitest run tests/unit/host/core/host-project-catalog.test.ts -t 'pages exact identities'`：**1 passed，9 skipped**。纯 mock 来源、1700 条完整长标题、实际 frame 分页。日志 `/tmp/integration-large-response-catalog.log`。
   - 之前首次整文件运行：9 passed，1 个旧 128 KiB 断言失败；随后修改该断言及完整标题预期并定向通过。整文件其他用例使用临时夹具，无真实 profile／SDK。
3. `npx --no-install vitest run tests/unit/host/native/native-text-transport.test.ts -t 'downloads losslessly'`：**1 passed，2 skipped**。日志 `/tmp/integration-large-response-text.log`。大于旧 32 KiB 的完整实际帧下载与原顺序通过。新增大 append 需父级同步 shared parser 后执行。
4. 离线 Cargo 1.98.1 已实际尝试：
   `CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target cargo +1.98.1 test --offline --manifest-path native/gpui/Cargo.toml --features serde_json/unbounded_depth --lib agent_wire:: -- --test-threads=1`
   首次发现新增测试使用错枚举名，已修复为 `AgentMethod::Status`；另一个实际编译阻点是上方第 2 处 `Incoming::ResponseChunk` match arm。**Rust 测试尚未执行通过**；日志 `/tmp/integration-large-response-rust.log`。父级补齐后复用同命令验证，features 入 manifest 后可省 CLI features。
5. 所属文件 `git diff --check` 已通过。未执行类型检查、完整 build、GUI、网络、认证、模型请求、真实 SDK 源或用户大会话读取。原工作树及其他 owner 修改保留。

## 父级集中补验

先完成三处集成，再跑 `agent_wire::`、原 `agent_client::` 纯测试及 `native-text-transport.test.ts` 全文件。Rust 新增用例覆盖大于 8 MiB 完整正文重组、pending 不提前释放、真实 connection_epoch/id/ticket，以及未知 ID／错误 sequence 只结束原 ticket。
