# Rust 普通回包 move 修复

## 结论与范围

已确认并修复 `native/gpui/src/text_transport.rs::Transport::receive` 的普通成功回包备用深拷贝。State／Resume 无 text transfer、无 download receipt 时直接返回原 `Response`；成功与普通错误均零分配。真实 download 初始回包也 move 入原 transfer，后续成功分支保留同一 payload，仅替换目标 text 字段。

本工作流只修改上述 Rust 文件及本报告。未修改 agent_wire/client、Root、BackendChat、Node、共享文档与任务。基线 HEAD `6d2f28a1`；其他工作流改动原样保留。

## 实际原票据路径核对

阅读 `agent_wire.rs::Session`、`agent_client.rs::supervise` 和本模块全部阶段，改动保留既有结算方式：

- 普通回包：`Session::receive` 先按真实 wire id 取出 method/ticket，guardian 经 transport 原样交回所属 owner。
- 上传：Begin → Append（实际编码帧边界／序号）→ Finish → 原操作。各下一请求继续使用 transfer 原 ticket 与 target，pending 以真实 wire id 换槽。操作成功 move 返回 Value，并恢复原 method/ticket。
- 上传后端错误：尚无 receipt 或已到原操作时直接返回；已有 receipt 时保存实际错误 Response，发 Release，等 Release 实际回包后返回保存的原错误。Release 本身失败沿旧规则结算原操作错误。
- 下载：仅 DraftsLoad、QueueEdit、sessions effect.take 的现有 receipt 字段启动 Read。原 Response 留在 transfer；Read 完成后仍等 Release 回包，再替换原字段并返回原 id/method/ticket。
- 下载后端错误：保存原 Response 的真实错误，再发 Release；Release 实际回包到达才返回保存的错误。
- 错序、坏 receipt、字段失配、下一次 `wire.read` 返回错误：只用四个标量 `connection_epoch/id/method/ticket` 构造错误 Response。下载保最初原 request id，上传保当前阶段 id 并恢复原操作 method/ticket，与修前映射一致。无完整成功 Value 备用副本。
- 停止：`retire_response` 保原实现。下载返回最初原 Response 的 operation-stopping；上传中间阶段恢复原 method/ticket；原操作阶段直接返回所属回包。
- 上述变化没有新增期限、限额、重试或失败锁；实际请求、释放和 pending 收口路径保持。

`history_pending` 的私有页／索引在 guardian 中提前分流，沿原路径绕过本模块。这里修复普通 State／Resume 给 guardian 带来的 clone/drop 开销，完整历史、索引构造、协议编码与 UI 跳转资格仍由其他工作流核查。

## 回归与测量

本模块使用真实 `Session::read/receive` 和协议 response 字节，错误报文交真实解析器，未用 mock 吞协议错：

- 普通 State／Resume 校验原 ticket/id/method、嵌套数组与字符串 allocation 指针保持；测试专用线程计数 allocator 校验 receive **零分配**，并验证旧 `response.clone()` 确实触发该计数器。普通错误字符串也保持原分配。
- 上传成功、Append 错误／Release 错误、坏 Begin receipt，核原 ticket、target、序号、实际 pending 收口。
- 下载多块成功、Read 后端错误／Release 后端错误、坏 Read receipt、坏 Release receipt、停止退休、下一请求派发失败，核原 id/method/ticket、待 Release 状态与最终空槽。
- 下载 metadata 字符串分配指针保持，证明原成功 payload 留在同一 owner。
- 修正本模块旧 schema 回归的陈旧断言：额外 extension 字段当前合法，改用非法 kind 验证实际 schema 拒绝，生产 schema 未变。

同一进程、同一 128 行 JSON fixture，构造与 wire 解析在计时外；各 32 次，旧包装行为按原 `response.clone()` 后 drop 复现，新包装调用当前真实 receive：

| 正文 | 旧备用 clone/drop 总 ms | 新 move 总 ms |
| --- | ---: | ---: |
| 1 MiB | 1.002563 | 0.000391 |
| 8 MiB | 4.091527 | 0.000300 |

这是局部热缓存合成测量；新路径时间接近计时精度，只用于确认与 payload 大小相关的复制已退出。未执行旧完整应用二进制，也未据此估算实机会话加载倍数。先前独立报告已记录 Node 分块重复编码、FIFO 与 Context → Index → 正文串行等其他延迟点；本轮未修改这些路径。

## 已执行

Rust `1.98.1 (48a229cea 2026-09-01)`，项目现有离线缓存：

```sh
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home \
RUSTUP_HOME=$HOME/.rustup \
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target \
cargo +1.98.1 test --offline --manifest-path native/gpui/Cargo.toml \
  --lib text_transport::tests -- --nocapture
```

最终 **10 passed，0 failed**，测试执行 0.04 s；`git diff --check -- native/gpui/src/text_transport.rs` 通过。首次运行暴露新增 fixture 的方法名／Resume target 及上述旧 schema 断言问题，修正后执行的最终结果如上。

未执行 GUI、SDK、profile、Auth、网络、安装、真实业务与全仓检查。未改用户资料。
