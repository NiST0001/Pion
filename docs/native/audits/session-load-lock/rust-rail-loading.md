# Rust 跳转条／加载精查

集成接续：下文保本分域阶段收据；协议编码／让行、Rust 索引门／轨道意图、空闲刷新与空模式重选接续已集中核验。授权大会话副本、最终测试及当前边界见[集中记录](../../history/gpui-session-load-performance-recovery.md)。

范围：`42742fa5` → `6d2f28a1`，仅源码与隔离纯测试。未读取用户会话、未启动 GUI／SDK／Auth 或提供商请求；现场症状仍需实际窗口对应。

## 已证实回归：早期索引沿已退休的字节门失败

- 基线 `src/host/native/conversation/history-encoding.ts::registerEncodedHistoryIndex` 使用 `frameBytes - 16 KiB`。当前 Node 改为实际 `frameBytes - envelopeBytes`，允许此前保留区里的合法索引页。
- Rust `history_index.rs::project_index_part` 在两版均重新编码整个 Value，再以 `1 MiB - 16 KiB` 拒绝。两端契约已分叉。
- 可达链：Context → `history_transport::drive_reads` → `ContextIndexRead::append` → `IndexPager::append_frozen` → 上述 `Budget` → driver 的 `Err(_) => break` → 放弃早期索引并继续全文传输 → 完整 Done 才从正文生成 index。因此合法大页会直接失去 earlyIndex，跳转条与全文一起迟到；较小页可正常先行，表现随内容变化。
- 最小修复：移除 Rust 投影层的重复编码及旧 reserve 拒门。物理 G1 帧仍由既有 wire 处理；逻辑 response 支持既有 chunk。target、selection、source、leaf、total、ordinal、entry ID、完整连续索引校验均保持。
- 纯回归构造实际合法页：**1,047,399 字节、1,910 个完整用户 landmark**，低于物理 1 MiB，高于旧 reserve 界线。先加测试运行旧实现，实际失败 `Err(Budget)`；修复后通过。索引 append 实测 **1.13853 ms**，本机单次样本，含投影／完整性核验；其余时间和现场速度无外推。
- 调用数变化：每个早期索引页由“1 次完整 JSON 重编码 + 1 次投影”改为“0 次完整重编码 + 1 次投影”。未新增请求、计时器、重试、容量门。

## Context → Full 与点击归属

- driver 在同一后台 Future 内先发布 Context，再逐页取得完整索引，最后续正文；每个 index 响应独立 wake，未见 Rust 强制等待 Full 的新门。大页失败是上节可达例外。
- `adopt_context_index` 核根 ticket、原 Context 的 Arc 身份、scope、pending／retired；`rail()` 接受 `is_context_preview()`，沿 `index_ticket()` 使用 earlyIndex。Context 阶段 complete-mode 的 pending 本身维持交互。
- 尚未装入正文的用户 ID：`jump_from_rail` 在同根仍 pending 时保留最后明确点击，沿原 gesture／ticket 等 Full 后本地放置，未静默消费为成功。Context 已有用户可直接以 SDK ID 定位。正常的下一次明确点击替换等待槽。
- 当前相较基线增加 `CompleteJump`，允许本地跳转替换同类 placement，取消完整 jump 对旧像素 viewport 的依赖，并在完整采用后复核 SDK 物理位置。上述修复已在 `6d2f28a1` 内，未重复修改。
- `history_rail.rs` 按 Pane bounds 独立测量，60 logical px 槽；只生成可见按钮，5／10 分隔保持。Button ID 由 selection + entry ID 形成，active／hover 和 index Arc 替换无新按钮代际；disabled 取 source-pending 或非 complete pending。按下 prevent-default 保编辑焦点；抬起核原 Button、主键／键盘 focus、窗口活性、当前 gesture。光效尺寸变更只改子 face，26 px 命中槽保持。
- 真正来源失效时 retained index 的 `SourcePending` 明确禁用；换源后须采用当前 index ticket 才重开。其外层为何失效、壳层 input gate／IME、`history_navigation` 闭包的 generation／edge_pending 属父域，需与加载主链联合核对。

## 父域性能疑点（未越权改动）

`backend_workspace/history.rs::refresh_history_source` 的当前入口相较基线去掉 `needs_source_refresh()`：每次合资格 pump 都先请求 `history_anchor()`，在 anchor 缺失时扫描 SDK rows，部分行还遍历 `tool_activity_groups()`，最后才 `take_display_history_refresh()` 判断实际无 hint。无 anchor 且前面多条空／unsupported 行时，该嵌套遍历可达 O(rows × groups)；基线无 source-refresh 时入口直接返回。正常 anchor 路径仍多做一次布局／锚点查询。建议父域在 `backend_chat/display_recovery.rs` 提供只读 `has_display_history_refresh()`，在此函数进入 viewport／anchor 之前用 `source_refresh || has_hint` 短路；原 hint 等布局可用才消费的规则保持。此处只提供接口建议，未先行调整消费时机。

## 验证收据

- 首次无本机 Cargo 配置的离线执行报缺缓存 `gpui-pre`，未联网；随后读取已有 `native/gpui/dev-runtime.local.json` 复用所属缓存。
- 红灯：`cargo test --offline --lib frozen_index_accepts_a_real_frame_above_the_retired_metadata_reserve -- --nocapture`，失败 `Budget`。
- 绿灯：同一缓存运行 `cargo test --offline --lib history_index::tests -- --nocapture`，7 项通过；限定于本模块纯投影。
- `git diff --check -- native/gpui/src/history_index.rs` 通过。
- 未跑全仓测试、GUI、真实 stdio transport fixture、真实 SDK 会话速度对照。这里修复的是已复现的 earlyIndex 延迟回归；全文整体加载耗时、点击现场失效和其他父域门仍须联合验收。
