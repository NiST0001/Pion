# Rust 目录渐进采用清理

## 范围

仅修改 `native/gpui/src/project_catalog.rs` 及同文件 pure 回归；未改 Node、owner pump、sidebar、聊天或窗口代码。

## 本轮清理

- 删除固定 512 items/page 限制，直接接纳 Node 实际 G1 字节装页；保 connection epoch、request ticket、generation、offset／nextOffset。
- 删除对象字段集合相等和 session 字段白名单的重复拒绝；读取所需类型化字段，扩展 metadata 可正常到达。
- 目录路径按绝对路径原字符串采用，删除 UTF-16 4096 长度门和逐段 canonical 拼写检查；点击仍携实际 cwd/path/id。
- 每页完成即增加显示 revision，首批项目／会话即时可见。扫描持同一 catalog 和索引，页间无整目录 clone／rebuild。
- 刷新移动并复用已显示目录。未发现旧行保持原目标，终段才清理实际缺失；失读分支保已显示行。相同 path/id 的 metadata 更新原槽，不追加重复行；真实 ID 替换立即提供退休证据。
- 终段按 mtime 降序稳定排序，未知置后，随后一次性重建 Published 索引。`sidebar/tree.rs` 的 Manual 路径沿输入顺序及已有 organizer rank，Recent／Oldest／Token 另有原排序，所以保终段默认 mtime 顺序；手动组织投影继续由原 sidebar 应用。
- `tick(enabled=false)` 保原 scan 和在途请求，并可继续后续页；`contains` 沿已显示精确目标，退休 connection 才退出目录资格。临时失焦／输入暂停沿 caller 控制展示与实际动作。

## 宿主接续（父任务负责）

当前 `backend_workspace/owner_pump.rs` 在事件循环后才调用 `project_catalog.tick`，原 25ms pump 可形成逐页间隔。Reader 的 `observe` 已即时采用页，宿主应在同轮处理目录响应后沿原 owner/ticket allocator 立即 tick／安排下一次 pump；无需新 timer 或新请求票据体系。

`backend_workspace.rs::project_sidebar` 按 reader revision 采用新视图。`sidebar/tree/catalog.rs` 仍在每次实际内容变化时构造显示 CatalogTree，`matches` 遍历目录；这段属父任务文件范围，尚有增量复用空间。原 route 含实际 path/id，metadata 更新保同 route，ID 更换改变 route；按压应继续核实际布局／裁剪与该精确目标，省去全目录 generation 失配退休。

## 验证

- 首次未指定本地 Cargo cache 的 offline 命令因默认 registry 缺 `gpui-pre` 结束；未联网补依赖。
- 采用 `native/gpui/dev-runtime.local.json` 已有 Cargo/Rustup/target cache，执行 `cargo test --offline --manifest-path native/gpui/Cargo.toml --bin pion-native-dev project_catalog::tests -- --nocapture`：8 项 pure 回归通过。
- 覆盖超过 512 项单页、渐进可见、同 path metadata 终段补齐、mtime／索引重建、暂停资格、刷新保旧行、真实 ID 替换、epoch／ticket／offset 归属和失败显式重试。
- `git diff --check -- native/gpui/src/project_catalog.rs` 通过。
- 本轮未操作真实 GUI、资料、认证、网络、安装或提交；实际窗口延迟与视觉仍待所属验收。
