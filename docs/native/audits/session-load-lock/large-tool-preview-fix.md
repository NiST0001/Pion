# 完整历史大工具预览：2048 遗留门清理

## 修复范围

`native/gpui/src/history_browser/complete.rs::association_entry` 的 `_pionToolOutput.text.len() <= 2048` 仍在丢弃完整工具输出。本次仅将该条件改为字符串实际类型检查，完整保留收到的文本；对象字段数、version、omitted 类型、来源、关联、SDK ID、原根 ticket 和实际 owner 保持原路径。无新增 quota、deadline、自动重发或防御分支。

新增纯回归 `complete_preserves_large_tool_output_through_prefix_refresh`：一份 86,016 字节、含转义及换行的实际工具输出，经完整分支提交，再经已确认 prefix 的增量刷新，逐字核验工具 receipt、关联 result ID、truncated=false 及最终根 ticket。

## 实际红绿回归

复用 Cargo 1.98.1 与现有离线缓存：

- 先保留旧条件运行新增纯用例，真实失败：`left: None`、`right: Some(86016)`，工具结果在 Full 提交后丢失。
- 删除长度条件后，`--lib history_browser::complete`：21 项通过，含新用例、原完整分支、prefix、失败续块、跨 ticket 及旧完整缓存测试，执行约 0.02 秒。
- `--bin pion-native-dev backend_chat::history_transport_tests::pipeline:: -- --ignored --nocapture --test-threads=1`：三项新增真实 stdio 数据保真回归全部通过。沿原 fixture，先收实际 Child exit、stdio EOF、guardian 正常 Closed，再执行最终大输出保真结算；无修改 pipeline tests 或 peer。
- `git diff --check -- native/gpui/src/history_browser/complete.rs` 通过。
- 最初误用 `--bin` 筛纯用例得到 0 项，随后改为实际所属 `--lib`，上述红绿结果均来自真实执行用例。初稿测试字段名编译错误已修正后才取得红绿收据。

命令环境：

```sh
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target
PION_WIRE_TEST_NODE=$HOME/.local/share/vite-plus/js_runtime/node/26.15.0/bin/node
PION_HISTORY_TRANSPORT_TEST_ROOT=/tmp/pion-history-preview.UKbapp
```

fixture root 由本次 `mktemp -d /tmp/pion-history-preview.XXXXXX` 新建。执行命令使用 `cargo +1.98.1 test --offline --manifest-path native/gpui/Cargo.toml`。无真资料、GUI、SDK Agent、Auth、网络或安装。

## 完整值实际成本

一次本机开发缓存定向运行；覆盖 Node→真实 G1 stdio→guardian→生产 driver→BackendChat 采用，消费器每 16ms 取一次发布，范围止于 BackendChat，无 Root paint／输入结论。

| 数据 | root ms | Context ms | early index ms | worker done ms | Full ms | 最大采用 ms | peer body span ms | 物理帧 / 字节 |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| 36k / 大工具预览 | 43.08 | 59.18 | 91.32 | 892.11 | 894.84 | 0.04 | 502.47 | 180 / 14,325,771 |
| 同数据 / 明确 index 错误 | 41.24 | 57.32 | 无 | 832.67 | 844.74 | 0.03 | 484.37 | 178 / 13,313,574 |
| 36k / 长正文 / 更大预览 | 328.71 | 344.83 | 409.12 | 2672.30 | 2675.31 | 0.04 | 1740.73 | 1529 / 272,322,063 |

各用例 142 次 page RPC；正常索引 3 次，错误索引 1 次；三项总执行 4.78 秒。正常大预览保留 128×1024 次 `tool output line\\\"\n`，大数据保留 1024×1024 次；最终工具组逐字核验通过。

上一批丢值状态单次 Full 约 861 / 796 / 2427ms，本次完整值约 895 / 845 / 2675ms。仅为不同时间单次观测，宿主并行负载及调度有差异，尚无重复采样归因。原始传输本来包含这些字节；本次恢复 Full 关联缓存及最终工具组中的完整文本，额外复制成本真实存在。

## clone / merge 热点核对

- 本次完整传输逐块只向 `transfer.data.raw` extend。`association_entry` 为当前结果的完整输出 clone 一次；末块 `collect_complete_tool_receipts` 通过原 ID map 关联，再复制输出到 receipt。未发现该函数按每个后续 chunk 重新 clone 已累计完整输出。
- `CompleteCache::prefix` 在有效末块将保留 raw 范围 `to_vec()`，含工具输出的深复制；工具 receipt 重建及 `ToolActivityCall::from` 的 `receipt.result.clone()` 仍需完整字节复制。这些为既有全量派生成本，本次保真后会实际承担。
- 单次 Full 的该路径为有限次数字节复制和 ID 的 BTree 操作，源码及本次结果未显示新增 O(n²) clone/merge。当前三用例的数据形状差异较大，单次计时亦缺少规模梯度，故未以这些数据宣称全链路线性。
- 连续进行“保留越来越长 prefix”的多个刷新，既有 `prefix` 深复制和最终全分支工具派生会重复处理累计输出；若每次只追加少量而历史持续增长，累计工作量可形成 O(n²)。无关 live 重新发布工具组也会重新复制完整 summary。属于实际后续优化点；本次文件归属外未改此行为，也未通过丢值降低成本。

真实 ComputerUse 旧大会话加载、Root 滚轮及跳转条现场体验仍由父任务单独核验；该历史名称与已退出的 ComputerUse 当前实现分开记账。
