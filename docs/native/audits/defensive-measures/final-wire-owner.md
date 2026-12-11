# Rust wire / owner 收尾

范围：A02、A03、A04、A06、A07、A23、D01、D08、B16。保留工作树原有修改；本次只编辑所属 wire、client、owner、text transport、chat display recovery、shutdown 及所属单测。共享说明与任务状态交父级整合。

## 逐 ID 实账

| ID | 本范围结果 | 真实资源事实 / 跨层工作 |
| --- | --- | --- |
| A02 | 已处理普通异常扩大。已建立连接中的坏显示载荷、未知未来 response/channel/message、旧 sequence 均保连接；可定位坏 response 返回原 method/ticket 的 `invalid-response`。handshake、ready、stopped、response/event 外层及 display hint 接纳扩展字段。 | 真正 framing 长度错误、EOF、Child/stdio/IO 失败仍沿原 guardian。未知消息保原请求至实际响应或资源收尾。 |
| A03 | Rust 丢序恢复已接：guardian 在后续有效事件出现 sequence gap 时先发布现有 `domains:127` 缓存失效 hint；普通坏显示帧沿同一 hint 恢复。State、权限、提问、Auth、验证、生图沿原读取来源。当前未落盘选择的缓存 State 恢复省去 sessionPath 门，只读 State，零 Start/Resume。 | **Git 自动只读恢复待父级跨层接入**，见下方精确调用点；本行尚待该项整合。Clipboard 的一次性系统意图保持原独立 owner，零重放。 |
| A04 | 普通显示/响应错误已退出全连接 Fault；Ready/Failed/Closed 仅描述实际资源生命周期。匹配响应仍释放原 ticket；旧所属响应保当前请求。 | 真实 IO/启动/关闭失败继续采用原失败事实；本轮无 reconnect 或自动重启。 |
| A06 | 已核原 panic 收尾继续等实际 child.wait / worker.join，无永久 thread::park。补齐 spawn 前已结束失败的 completed 事实，释放 UI pending。 | guardian 回执丢失、join 未确认及已创建 Child wait 未确认继续保原未知；pid=None 本身仅作元数据，未据此推断完成。 |
| A07 | window/UI-store 调用已返回的错误记作当次错误，退出判断单独核真正 GPU、视频、picker 收据。 | GPU 完成未知、视频实际未结束、picker Future Pending 继续持原资源；无新增定时器、park、重启。shutdown 模块本次静态核对，未跑窗口。 |
| A23 | 静态核对 `system/file_picker.rs::finish`：Future Ready 错误已记日志并清原 request，返回 Ok；真正 Pending 保原 Future。 | 该文件属父级/其他 owner，本次原样保留。shutdown 仅读它的真实完成结果。 |
| D01 | 去普通 28 / 总 32 请求额度；command 与 writer FIFO 省去按 32 个请求拒绝的通道容量；PendingSlot 仅计实际请求。去已编码帧的重复 JSON 再解析；Git 文本常量沿共享 FRAME_BYTES。 | G1 实际 payload 1 MiB、4 字节 byteLength、UTF-8/JSON 解释、真实 request ID / ticket / owner 关联保留。8 项 publication/IO 队列仅作实际线程背压，32 项循环仅作一轮公平批次，无请求总数拒门。 |
| D08 | 去 16 KiB 转块阈值及 32 KiB 文本拒门。只有实际编码后的原请求超 G1 帧才启动 transfer；append 按完整编码 envelope（含转义、target、id、sequence）选择最大 UTF-8 边界。download chunk 省 32 KiB 门。坏 transfer 回执失败原业务 ticket，保连接。 | opaque ID、sequence、finish/release 关联、guardian-private Text 方法及真实分块顺序保留。Node 对端需同步接纳帧内较大 chunk，交父级核对。 |
| B16 | 已核 `PanelReadQueue::settled` 仅释放原 flight；当前/旧计划普通失败均保后继读取。已有定向单测通过。 | 真实在途 flight、计划代际与 dirty 表单采用资格保留；本次无需追加实现。 |

## 父级精确调用点

1. **Git 缓存恢复**：`BusinessWorkbench::cached_display_invalidated` 已调用 `GitPanel::display_invalidated`。`native/gpui/src/workbench/git/mod.rs::display_invalidated` 当前仅设置 `display_dirty_after`。请在该层沿已有 `request("status", json!({}), cx)` 只读 snapshot 路径安排恢复；已有 pending 保实际收口，后继 dirty 保留。可新增该层 `advance_display_recovery`，由 `BusinessWorkbench::cached_display_invalidated` / 原泵调用。其 `receive`、`rejected` 为实际 flight 释放点。保已读差异/表单，零写入、零 SDK Start。
2. **Node 文本对端**：Rust `Transport::start` 已按 G1 实际大小决定 transfer；`TextAppend` 可能超过旧 32 KiB。对端 append/read 应仅按真实 frame 与原 sequence/opaque ID 关联接纳。
3. **测试入口**：新增 `backend_chat::display_recovery::tests::display_recovery_of_current_unsaved_selection_reads_only_existing_state` 位于 binary-side 模块；本次未编译/执行该 binary 测试，交父级集中验证。
4. **Clipboard 语义载荷**：`native_clipboard::validate` 属另一个 owner，仍有自身精确 receipt 字段和 64 KiB 文本门。其失败如今局部处理并保连接；若全 103 组还需清理该载荷门，请在原模块处理，保实际系统 ACK 与身份关联。

## 实际验证

使用现有离线缓存、Rust/Cargo 1.98.1，均为 `cargo test --offline --manifest-path native/gpui/Cargo.toml --lib <scope> -- --test-threads=1`：

- `agent_wire::`：37 passed，1 ignored。
- `agent_client::`：21 passed，2 ignored（含 text transport 与纯 guardian/request 模型）。
- `read_only_owner::`：6 passed，1 ignored。
- `business_wire::`：6 passed。
- 所属修改 `git diff --check` 通过。

日志：`/tmp/final-wire-owner-agent_wire.log`、`/tmp/final-wire-owner-agent_client.log`、`/tmp/final-wire-owner-read_only_owner.log`、`/tmp/final-wire-owner-business_wire.log`。

首次未指定项目缓存的离线 Cargo 尝试因本机默认 index 缺 alacritty_terminal 结束；随后显式复用 `dev-runtime.local.json` 的 cargo-home/target 完成以上验证。未安装依赖、联网、运行 GUI、启动 SDK、读写真实 profile 或完整 build。shutdown 与 chat binary-side 新增用例仅完成源码/静态核对。
