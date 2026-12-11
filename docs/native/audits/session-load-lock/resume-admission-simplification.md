# 明确恢复：移除显示 State 串行前置

## 改动范围

- `native/gpui/src/backend_chat.rs`：`can_resume` 移除 `state_ticket.is_none()`；实际 Resume 成功派发后清旧 State 的显示采用票据，原 `Pending` 与 wire 请求保留至匹配回执。派发失败保原 State 采用资格。模式沿原 `invalidate_idle` 和 Resume 采用时 `runtime_changed` 路径退休旧读，无新 guard、latch 或 deadline。
- `native/gpui/src/backend_chat/catalog_navigation.rs`：明确目录点选的 `commit_catalog_open` 省去恢复前 State；只做选择的菜单路径继续原 State 读取。普通本地选中若已派发 State，Resume 直接推进并退休旧采用资格。
- `native/gpui/src/backend_workspace/owner_pump.rs`：仅修改 `advance_row_open` 所在条件；已接纳的明确意图按原选择／owner 推进，省去窗口焦点与临时 Composer 输入暂停前置。该文件已有 Catalog 改动完整保留。
- `native/gpui/src/backend_chat/runtime_state.rs`：仅回归测试改动，运行时采用实现保持原路径。

保留原选区／IME／草稿 Entity 的点击准入及交接；`selected_on_host`、真实 Start／Send／Resume／Abort 和队列 mutation 原槽、trust／policy、target／selection／backend／client 归属保持。无自动 Resume、Prompt、mode 或 idle 补值；完整且匹配的 Resume `info` 继续提供权威运行事实，缺失或异常沿原 State fallback。无 Node、光学或列表 reader 改动。

## 定向证据

1. **先红**：新增 held State 回归后，原实现在 `an accepted row click advances past a held display State` 断言失败。
2. **后绿**：held State 尚未返回时先发 Resume；旧 absent State 分别在 Resume 前／后返回均仅结算原请求，新 active／build 模式保持。一次明确点击仅发一次 Resume。
3. 真实 Start／Send／Resume／Abort pending 保原槽，旧 State 和 mutation 票据均保持；换选后旧 Resume／State 回包只结算原票据，原运行事实留退休状态。
4. 旧 mode 读覆盖 Resume 派发前、派发后两种时序，旧 inactive／plan 回包保持新 active／build；之后 YOLO 所需新 scoped 读沿原路径。缺模式及真实 inactive 的既有回归保持。
5. 明确 Catalog 采用只安排恢复意图，零恢复前 State／提前 Resume／Send；原菜单仅选择回归保持。

最终离线命令（已有缓存）：

```sh
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home \
RUSTUP_HOME=$HOME/.rustup \
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target \
cargo test --offline --manifest-path native/gpui/Cargo.toml \
  --bin pion-native-dev backend_chat:: -- --quiet
```

结果：108 passed，0 failed，7 ignored；测试执行约 0.03 秒，增量编译约 28 秒。`git diff --check` 对四个相关源文件通过。

最初未带本机缓存路径的 offline 命令因 `gpui-pre` 缓存未解析退出；之后未限定 `--bin` 的尝试遇到已有 `tests/transcript_replay` 集成测试导入错误，故后续使用上述限定 bin 的定向回归。实现中曾把模式退休提前单独抽出，原时序回归指出 Resume 在途的新模式读仍需原采用阶段退休；最终保留原运行时模式实现，仅增加测试覆盖。

## 边界与交接

已复核 `AGENTS.md` 所属准入／权限／真实在途规则及 `docs/feature-contracts.md` 当前业务首阶段章节。本子任务仅维护上述源文件和本报告，长期契约由主代理统一同步。

未启动 GUI、真实资料、Auth、提供商或网络；未安装、提交。窗口失焦／临时输入暂停的推进改动已源码核对，实际窗口手感与真实 SDK 延迟留独立验收；本回归证明派发顺序与票据采用，未测用户真实会话耗时。
