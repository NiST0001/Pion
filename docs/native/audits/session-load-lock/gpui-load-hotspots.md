# GPUI 加载 UI CPU 核验

## 范围与结论

对照 `42742fa5 → 6d2f28a1`，核查 `backend_workspace/chat_projection.rs`、`chat_view.rs`、`chat_view/history_rows.rs`、`chat_view/measurements.rs`。仅合成数据、离线纯 CPU 与 GPUI headless 布局；无真实资料、SDK、Auth、联网、GPU 或真实 GUI。

本域未找到足以解释多秒加载回退的新增同步整分支解析／全量测高。新增费用 footer 对 3 万条消息的本次独立样本约增加 0.46 ms；9 MiB 工具输出完整进入工具投影。首次完整文档发布仍有约 15 ms 同步 UI 工作，前置工具／消息投影另约 21 ms：这条链会占窗口线程，规模继续扩大时值得关注。本次保持实现，仅加入可重复的合成探针；未引入裁剪、quota、超时或 gate。

## 源码链分层

1. `backend_chat.rs::advance_history_work` 消费后台 Context／Index／Done；Context 调 `front.adopt_context_work`，Done 用 `replace(front, done.browser)`，旧对象交 `drop_history`。完整派生和 live rebase 走既有 executor。本域文档发布在此后进行，后台投影计时与窗口发布计时须分开。
2. `Workspace::project_chat` 在窗口调用链内投影。`dirty` 为 false 直接退出；为 true 时构造 `ChatRowsKey`，逐工具检查图片来源。只有 key 或 mounted publication 变化才 `project_tool_groups`／`project_timed_chat_rows`，复制整份可见消息正文和工具 summary；普通 status 更新走 `set_backend_status`，保原 Rc rows。
3. 此版本相对 427 的直接增量：`show_cost` key、每 assistant 一次 `message_cost` 查询、轮末 label；工具 summary 的旧长度拒门退出后，`Rc::from(text.as_str())` 接纳并复制完整文本。`history_rows.rs` 在比较区间无变化。
4. `ChatView::publish_backend_chat` 同步分离工具／summary，建立 `MergeRowIndex`，reconcile 活动组，比较新旧正文，保存稳定 render key 和阅读意图。工具组 reconcile 的实际实现位于 `tool_group_view.rs`，按 user 分组再调 `history_projection::match_tool_groups` 的 earliest-unused ID 索引，无新增全分支逐组嵌套匹配。
5. `HistoryMeasurements::sync` 冷分支只填 96 px 估高；热分支沿真实 key 复用高度，只在已有 exact 行比较正文。`layout_row_window` 从 viewport 附近布局，`BackendRowContent` 仅在被曝光时更新 Markdown；屏外 cached Entity 仅换 rows/index 并置 dirty。新增 jump motion 只用于显式定位和已测量跨度，额外跳转门由父任务核查。
6. `backend_workspace.rs::update_panel` 仅更新 scope；相同 scope 立即返回。当前源码无 `ToolPreview` 符号。该函数自身未做完整消息 document／工具输出复制。drawer 的实际渲染归 `ActivityBody`／`tool_group_view`，与本域 transcript 的可见布局分开。

## 合成收据

`native/gpui/src/backend_workspace/chat_load_hotspots.rs`：3 万条稳定 SDK/render key 消息、1.5 万工具组、最后一项 9,437,184 B 工具输出；每条 assistant 简短 Markdown。投影回调计数断言每次恰为 `2 × entries` render-key 查询、每条 assistant 一次费用查询、每个 call 一次图片回调。发布后保 3 万正文行，100 次同状态更新保原 Rc，重新独立构造工具对象后再次发布，完整 9 MiB 内容断言通过。

`native/gpui/src/chat_view/load_hotspots.rs`：同样 3 万正文行，复用现有 `history_geometry_tests` 的显式 visible-layout seam，在 headless 隐藏宿主内调用真实 `layout_visible`。4 次布局只实例化／测量 6 行，屏外 Markdown 保持惰性。该收据覆盖布局和 Markdown 首次解析，未覆盖实际 paint、Root 合成和桌面输入。

同一测试二进制串行单次样本（微秒；墙钟样本有抖动，无性能阈值断言）：

| 阶段 | μs |
|---|---:|
| 完整工具投影（含 9 MiB 复制） | 8,495 |
| 消息投影，费用关闭 | 11,881 |
| 消息投影，费用开启 | 12,344 |
| 首次 `ChatView` publication | 15,284 |
| 独立重投影后的再次 publication | 17,989 |
| 100 次同 status 更新 | 7 |
| 3 万正文行 MergeRowIndex | 3,399 |
| 冷测高缓存初始化＋extent | 82 |
| 可见布局四次 | 6,088 / 69 / 54 / 58 |
| 实测／实例化正文行 | 6 / 6 |

“费用关闭”用于隔离本轮费用 footer 增量，未冒称旧 commit 全链二进制测速。未构建旧工作树，也未比较旧／新 Root 的真实 UI 延迟。

执行：

```sh
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home \
RUSTUP_HOME=$HOME/.rustup \
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target \
cargo test --offline --manifest-path native/gpui/Cargo.toml \
  --bin pion-native-dev synthetic_chat_ -- --ignored --nocapture --test-threads=1
```

两项通过；所改文件 `git diff --check` 通过。开发探针初版直接 draw 在 headless 隐藏窗口测得 0 exact 行，已改用既有显式几何接缝；该失败揭示测试宿主可见性差异，未作为产品回退证据。

## 给父任务的精确交接

- 若 owner 仍对每个 Chunk／Index／State 设置 `dirty`，本域 key 会挡住无关事件的整文档重建，但图片 source 表仍每次扫描工具。仅当实际 `display_revision`、active/panel/ready、来源或 key 改变时才重新复制全正文。可通过调用 `project_chat` 前后的耗时及 `display_revision` 变化定位真实重复来源；建议沿现有采样，不添运行 gate。
- Root 内每次调用 `project_chat` 的总耗时与后台 `advance_history_work` 发布间隔应独立记账；本次 3 万行约 36 ms 的首次同步投影＋发布尚存，未证实为相对旧版新增回退。
- 单个巨大工具详情的展开布局位于 `tool_group_view::render` 和工具 detail 组件，超出独占文件；本次只测完整工具对象投影和文档发布，未覆盖 9 MiB 工具文本展开。若现场卡顿只在对应轮次抽屉展开出现，应沿此接口追加定向 headless，而非裁掉输出。
- 未测实际 Root／IME／真实 rail hitbox，未覆盖图片缩略图、TurnFileChanges 大 diff、全 Markdown 单条巨消息。这些范围继续保持待验。
