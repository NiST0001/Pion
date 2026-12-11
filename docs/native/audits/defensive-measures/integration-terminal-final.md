# Terminal 最后消费链

## 修改范围

仅修改：
- `native/gpui/src/backend_terminal.rs`
- `native/gpui/src/terminal_pane.rs`
- `native/gpui/src/backend_terminal_tests.rs`

移除失效的 MAX_DATA／MAX_SESSIONS imports、INPUT_BYTES 累计输入拒门、snapshot／insert 会话数量硬门及 IME marked text 长度门。VT 正数／最小列行、真实 sequence、所属 PTY／epoch／ticket 和在途 write 单槽保持。

输入保留原始 UTF-8 字节顺序，完整 business.request envelope 用现有 G1 encoder 测量 JSON 转义后的帧大小，在 UTF-8 边界选取前缀；两处 wire 数值身份预留合法最大十进制位宽。仅单帧受 G1 上限约束，总输入继续排队。Bracketed paste 与 VT 控制串沿原顺序跨帧。

写入已调用失败：该帧只记录未确认事实，零自动重发；尚未调用的后缀留在所属队列并暂停，后续明确输入接续未调用部分。请求未接纳则完整放回当前前缀，同样等待明确输入。明确 Close／隐藏／切所属仍沿原退休路径处理未接纳输入。

普通 read 失败保旧 VT 与 notice，输入和明确 Close 继续可用；读取保持暂停，重开面板或明确当前打开意图安排一次 snapshot 重读，成功后恢复正常 pull。snapshot 失败留待下次明确意图，逐帧 drive 保持安静。普通 Close 未确认释放当前关闭意图，允许用户再次输入或 Close；实际 closed 仍只采用原服务匹配回执，真实 flight 保所属。

## 验证

执行：

```sh
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home \
  cargo +1.98.1 test --offline --manifest-path native/gpui/Cargo.toml \
  --bin pion-native-dev backend_terminal::tests -- --nocapture
```

最终 8 项纯定向测试通过。覆盖大体积转义／Unicode／bracketed paste 完整串接、完整帧编码、write 单槽、失败后保后缀且零自动重发、未接纳恢复队列、read 失败保画面／输入／Close、Close 失败后再次明确 Close、snapshot 重开恢复及超过旧会话上限。原隐藏增量读取、resize、真实 close 回执和自然退出定向回归继续通过。

`git diff --check`（上述三个文件）通过。日志：`/tmp/pion-defense-complete/integration-terminal-final.log`。首次未指定缓存根的 offline 命令缺 alacritty_terminal；补上既有 CARGO_HOME 后通过，未联网／安装。编译仍有范围外既有 `freeze_rewind_editor` dead-code warning。

未执行 GUI、真实 PTY／OS 操作、SDK／网络／profile、全仓构建或全仓检查。测试编译收据与真实平台／IME／PTY 验收分开记录。
