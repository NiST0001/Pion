# 完整历史 stdio 管道：分段延迟与保真

## 范围

基线为 `6851d0f7`，旧版对照为 `42742fa5`。当前工作树源码为准；未使用 CodeGraph 工作树。

新增专用 fixture：

- `native/gpui/src/backend_chat/history_pipeline_peer.cjs`
- `native/gpui/src/backend_chat/history_pipeline_tests.rs`
- 由现有 `history_transport_tests.rs` 接入。

实际链路：独立 Node 子进程 → 4 字节长度前缀真实 stdio → 物理 G1（含 response-chunk）→ ReadOnlyClient 的 reader／guardian／writer → 原私有 HistoryReadPort → GPUI background_executor 上的生产 history_transport::drive → BackendChat.advance_history_load 实际采用。

消费端每 16ms 调用 owner.poll 与 advance_history_load，观测 Context／Index／Done 三次发布。另有原有定向测试，停掉 UI owner polling 后依然完成所有 body 续块。

**覆盖止于 BackendChat 发布。真实 Workspace owner_pump、Root 输入资格、MainView 投影／布局／paint 未纳入运行；16ms 消费器仅模拟泵频率。** 未运行真实业务、SDK Agent、认证、网络、profile、用户会话或 GUI。Node peer 只生成内存数据，私有临时目录只存 fixture 文件。

## 合成数据与实测

36,000 个混合物理 entry：12,000 user、12,000 assistant（含真实合成 call ID）、12,000 toolResult；包含一份大转义工具预览，Context 与 Full 均经真实 G1 传输。

142 次 page RPC = 1 次 Context + 141 个 256-entry Full 页；正常索引 3 页、12,000 landmarks。没有按条目读取文件或再次重读整分支。

本机定向一次运行（开发优化缓存；非跨机性能承诺）：

| 数据 | 根响应 | Context 采用 | 早期 Index 采用 | driver 完成 | Full 采用 | Node body 请求至最终实际 write 返回 | 物理帧／实际字节 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 36k、小正文、大预览 | 41ms | 57ms | 73ms | 849ms | 861ms | 506ms | 180／14,326,943 |
| 同数据，明确 index 错误 | 41ms | 57ms | 无 | 786ms | 796ms | 483ms | 178／13,314,710 |
| 36k、长正文、更大预览 | 306ms | 322ms | 370ms | 2413ms | 2427ms | 1587ms | 1529／272,323,235（259.7MiB） |

Full 单次 BackendChat 采用约 0.02–0.03ms；driver Done 到消费帧约 10–13ms。上述计时包含真实序列化、实际 pipe 写、G1 chunk 复原、异步唤醒、完整投影及关联，远超单独 Value.parse 范围。

**保真回归发现：** 增加“最终 tool group 中仍保留逐字大预览”断言后，三种数据均失败。`history_browser/complete.rs::association_entry` 仍用 `text.len() <= 2048` 接纳 `_pionToolOutput`；超长预览在 Full 关联快照中被省去，最终 summary 为 None。`42742fa5` 同样有这一条件。故上表大预览的传输成本真实存在，最终关联成本包含该省略路径；完整数据最终保真尚待负责该文件的父域修复。本子任务遵守文件归属，未修改该生产文件。

新回归将保真失败断言安排在原 owner 的正常 Closed 收据之后，正常关闭继续等待 Child exit、stdio EOF、worker join。未添加生产超时、配额、重试或自动发送。

## 针对性排查结论

1. **Future／executor**：生产 Workspace 直接 executor.spawn(task).detach；一个 root 一个驱动任务。每页 await 回到同一任务，无每块新线程。fixture 使用同一 GPUI background_executor，142 个 RPC 在 16ms 消费器下约 0.5–1.6 秒完成 body 传输。若每 RPC 等一帧，仅 141 页就至少 2.26 秒；实测 body span 明显更短。
2. **sync_channel(8)**：public ClientEvent 与 io_rx 仍是八槽。私有 body／index reply 在 guardian 中被 history_pending 截获，直接投递 async_util 单次 mailbox，未进入八槽 UI 事件队列；运行逐帧确认 owner.poll 没有收到私有续块。io 八槽仍会对实际 reader 施加背压，但 guardian 自行消费，无 UI 逐页 baton。
3. **guardian 空闲等待**：10ms 是 child-exit probe；CommandLane::enqueue 与 stdio publish 都 signal 同一个 hints，等待可立即唤醒。此结构旧版已有，本次无新增固定逐块等待。
4. **索引错误**：read_index outer/inner 错误、epoch 失配或 append 错误均 break，随后读 Full。合成明确错误已复现“Context 保持、早期 rail 缺席，Full 后才有完整 rail”。这是已有静默降级；尚无真实事故的 index 错误包。未加自动重试。
5. **Root allowed／visible**（源码核对，非运行收据）：owner_pump 在每帧 guard 后无条件 advance_history_load；complete mode 的 PageGuard 在 allowed 失效时移除 placement，只有实际 scope 变化退休整页。ReadingSession::retire_view 同样跳过 complete history 的 retire。独立 early-index driver 无 Root allowed 门。真实显示是否被隐藏、MainView 是否迟迟发布／布局需父域单独测量。
6. **Full 根与旧 source**：transport 每块核 epoch、root、ticket；HistoryBrowser 检查冻结快照和位置并线性累积，最终合并一次。该驱动未自行重复派发完整分支。真实 runtime push／display-invalidated 造成额外刷新与 UI rebase，超出此 fixture，留父域跟踪。

## 427 对照：相同与新增

- `git diff 42742fa5..6851d0f7 -- native/gpui/src/backend_chat/history_transport.rs` 为空。Context→串行 index 页→Full 页→Done 顺序完全相同，含 index 错误静默 break、每块 await 和最终来源核验。
- 固定 reader／writer／stderr 线程、guardian、io sync_channel(8)、public event sync_channel(8)、可唤醒 10ms idle 等待均已有。
- 当前移除了旧 command 32 槽、writer 32 槽与 pending 数量准入；这些变化未增加正常历史等待。
- 当前新增跨物理帧 response/event 重组。旧版无 response-chunk 支持，单帧仍为 1MiB；相同大工具预览完整值在旧版无法用当前逻辑分片协议直接对照。**未声称执行过旧版同数据时延。** 旧版的“小显示值／裁剪”速度与当前完整大值传输需按实际输出字节分账。
- 当前 Root display-invalidated 恢复可安排后续显式显示刷新，旧版无该分支。这里未生成失效事件，故暂无其重复传输实测。

## 验证命令与实际结果

```sh
PION_WIRE_TEST_NODE="$(command -v node)" \
PION_HISTORY_TRANSPORT_TEST_ROOT="$(mktemp -d /tmp/pion-full-pipeline.XXXXXX)" \
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home \
RUSTUP_HOME=$HOME/.rustup \
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target \
cargo test --offline --manifest-path native/gpui/Cargo.toml --bin pion-native-dev \
  backend_chat::history_transport_tests -- --ignored --nocapture --test-threads=1
```

- 初次默认 Cargo home 离线编译缺 gpui-pre；切至既有专用缓存后成功构建，无安装或联网。
- 保真断言加入前：该域 7 个定向 stdio 测试通过，均正常 Closed。
- 保真断言加入后：3 个新增大数据测试在最终 summary 检查失败；定位上述原有 2048 门。失败现场未留下 fixture Node 进程。当前新增断言继续追踪完整值保留；父域修复后须重跑。
- 不据本 fixture 宣称真实 244MiB 用户会话或 Root 观感已修复。
