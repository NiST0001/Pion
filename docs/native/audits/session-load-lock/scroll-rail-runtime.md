# 大会话滚动／轨道：实际 Root 的限定核查

基线：`6851d0f7`，静态对照 `42742fa5`。仅合成数据、GPUI headless；未读用户会话、启动 SDK／认证、联网或操作真实 GUI。

## 本域结果

新增 `full_history_real_root_preserves_tracked_range_and_mounts_early_rail`，直接挂载 `MainView → gpui_base::Root`，经过真实 render／layout／prepaint，使用实际 `ScrollHandle`；未套先前 `Page` 包装，未手设 `input_enabled`、`measuring_visible`、`following` 或布局代际。合成 17,238 行、663 用户锚点，末行有 2,048 段文字。沿既有 headless 展示接缝与 `present_history_layout_for_test` 准入排版。

本机单次结果：12 次显式帧约 216 ms；真实滚动范围 2,058,751 logical px；Root 预绘登记 21 枚轨道面。实际 handle 从尾部上移 192 px 后仍保留上移位置。轨道意图闭包取得当前选择／手势。

**覆盖边界**：headless 的平台窗口始终 Hidden、inactive。本测试明确发送一次 GPUI `PlatformInput::Scroll` 并确认手势保持，记录物理输入受平台可见／活性门拒绝。因此上述结果只覆盖 Root 挂载、排版、范围与手动 handle 位置保持；真实滚轮、持续变高时的 follow／range 补偿、轨道真实点击仍待可见窗口收据。此测试未复现用户的持续失活，故本域未改运行逻辑、未声称已修复。

## 实际调用链与可使症状出现的条件

1. `MainView::layout_page` 只在 `chat_visible && presented && !oneiron_home` 挂正文。`panel_open` 传入 transcript 与 rail 的 blocked；Composer 隐藏或正文离场还会 `retire_history_placement`。真实 Root 的 `presented` 来自窗口 visibility。任何长期错误的 presented／panel／pane 判定会同时影响滚轮与轨道，局部 ChatView 手势测试覆盖不到这层。
2. `transcript_impl` 每次 render 调用 `viewport.invalidate()`；对应 `BackendHistoryRows` 携该 generation。只有匹配代际且非 blocked、窗口 visible、真实 clip 宽高均正时，prepaint 才开启 `input_enabled` 或 `measuring_visible`。本轮静态对照里，两项互补，单纯 `settled=false` 保留物理滚轮；长期双 false 应追窗口、blocked、实际 clip 或代际归属。
3. `settled` 来自 `!seek_waiting && !jump_reflow && after==before && admitted`。`admitted` 核 parent 所承认的实际高度与当前估值的设备像素范围。高度连续变化时 reading／rail 位置收据会持续 Pending；`rail_visible` 与 rail 本体挂载均独立于 settled。若实际长行高度始终变化，先采 `before/after/bounds.height/scale/admitted`；缺该组运行值时，尚无法排除范围反复变化。
4. 真滚轮命中正文后，`record_input` 递增手势并立即清 following、pending-bottom、jump、reading placement、merge placement。`6851d0f7` 新增：非 settled 帧绕过 smooth spring，直接写实际 handle，避免范围变化先退休 spring。随后只有明确向下且核到尾部才重新 follow。持续向上仍回底，应分别核事件是否进入 handler、是否通过 `accepts_physical_scroll`、是否实际写 handle、下一帧哪一条 placement／follow 重写它。
5. 手动阅读的范围补偿在 `layout_visible` 只于无 placement／merge／tail、已显示、当前阅读行具有稳定高度时建立 `merge_placement`；补偿绑定实际手势。后续物理输入会退休它。跨帧“上移后被拉回”仍需记录新补偿的行 key 与 old/new top，当前合成 Root 仅核静态 handle 移动。
6. rail 本体要求 backend `Ready`、至少两个 landmarks、`viewport.selection == projection.selection`，以及非 blocked。它完全不要求正文 settled。`edge_pending` 拒绝 rail 意图；完整历史模式中，Workspace 仅在尚无 loaded／Context 的 pending 阶段设该值。若 Full 后仍为 true，应追 `set_history_input` 的上游 browser 状态。
7. **Full 后旧索引可见却点击失效有明确路径**：`HistoryNavigation::rail` 在 `index_ticket/index` 缺失且 retained index 仍在时发布 `ActiveEntry::SourcePending`、`busy=true`；`history_rail::render_rail` 将按钮 disabled，并保旧轨道只读外观。`ChatView::set_history_rail` 也退休这时的 jump motion。此路径无需正文测量失败即可发生，应由 browser 的源失效／完整索引采用链进一步核查；本域未把旧源改成可点击。
8. rail 的有效矩形由 MainView 的 `top(topbar_inset)` 与轨道 `TrackLayout` 实测共同确定；body 仍在顶栏后滚动。上述 Root 合成预绘已产生真实轨道面，尚无可见窗口下的 hitbox／mask／pane origin 对照。

## 427 → 6851 对照

- `input_enabled/measuring_visible` 的可见性门、`record_input` 清 follow、Ready／selection／edge_pending、静态 SourcePending 行为均在旧链中；这些静态相同项只缩小差异范围，无法据此排除实际 Root／browser 状态回归。
- `6851` 的相关新增包含明确 Jump 的动画 trial／reflow，以及布局 admitted 从 logical 0.5px 比较改为设备像素邻接范围。无 jump 的物理上滚路径不进入 jump-motion 分支。
- `6851` 已删除 rail 意图对 render generation、input_enabled、focus-return 的依赖；真实源失效、实际按钮 disabled 与真实 IME 仍参与。先前只调 rail gesture 闭包的测试因此覆盖不到 SourcePending disabled／Root 裁剪。
- 同时保留完整索引、完整正文、真实 IME 与原光学登记。本域未新增期限、防御或软件额度。

## 已执行验证

- 初次默认 `cargo test --offline` 因默认 Cargo cache 缺 `gpui-pre` 退出，未联网补装。
- 随后使用 `native/gpui/dev-runtime.local.json` 中既有 Cargo／target 离线缓存：
  `cargo test --offline --manifest-path native/gpui/Cargo.toml --bin pion-native-dev full_history_real_root_preserves_tracked_range_and_mounts_early_rail -- --nocapture`
- 新 Root 定向测试通过；只有既有 `history_transport_tests::Flight.completed_at` dead-code warning。未运行全仓检查、真实窗口或 OS 输入；没有先红后绿的故障修复收据。
