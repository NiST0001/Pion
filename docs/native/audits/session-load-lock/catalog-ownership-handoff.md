# Catalog 跨代工作树改属

## 范围与事实

本轮独占 `native/gpui/src/project_catalog.rs` 及内置回归。最新可见 `session-metadata-review.md` 面向 Node metadata；题述最终 P2 按 Source 事实复核：`Scan::new` 保留前代项目／分支索引，`worktree` 遇已有 cwd 且 parent 改变直接返回 `None`，合法 fallback 页进入 STALE，后续刷新重复失败。

## 修改

- 复用 `seen_branches` 区分前代保留分支与本代已发布分支：前者可沿当前 producer 的 `projectCwd` 改属；后者仍沿原冲突规则处理。
- 移动原 `CatalogBranch`（含已有 session 行），更新旧／新项目的 branch references、移动行与受位移兄弟行的 path 索引。旧待删行保留至可读终页；局部 unavailable 保留旧行。
- 改属将旧／新 project 加入 dirty，并启用现有 reconcile journal。沿已有 `CatalogTree::update` 的 `tree.root` 路径接续稳定 cwd／session Rc/key，无新增 Source、nonce、hash 或准入门。
- 普通无变化刷新继续零 project／branch dirty；分页 receipt、真实 pending、终页发布与旧 press 的 target 身份判断保持原实现。

## 回归与验证

新增单一 Reader 回归覆盖：owned → fallback 独立 `/linked` → owned 恢复三代及下一代无变化刷新，跨页／空终页，原 session label 更新、新增／删除、旧行局部失败保留、兄弟 branch 位移后的索引、保持精确旧 target 的正面证据与真实删除后的负面证据。下一代无变化页断言 dirty journal 为空。

红：先添加回归、保留原实现，定向运行在 fallback 第一页得到 STALE（期望无错误）失败。

绿：复用 `native/gpui/dev-runtime.local.json` 的本机离线缓存：

- `cargo test --offline --manifest-path native/gpui/Cargo.toml --bin pion-native-dev project_catalog::tests -- --nocapture`：10 通过。
- `cargo test --offline --manifest-path native/gpui/Cargo.toml --bin pion-native-dev sidebar::tree::catalog::tests -- --nocapture`：7 通过；包含既有 Rc/key 保持、1000 页线性 adoption 与真实 SDK 身份替换退休回归。
- `cargo build --offline --manifest-path native/gpui/Cargo.toml --bin pion-native-dev`：通过；保留两个既有 `set_project_catalog` dead-code warning。
- `git diff --check -- native/gpui/src/project_catalog.rs`：通过。

首次未设置项目缓存环境的 offline cargo 缺 `gpui-pre` 索引，随后使用既有显式缓存完成上述验证。未安装或联网。Tree/source 文件仅阅读及运行既有测试；跨改属 Tree Rc／press 的额外端到端回归交父级／对应 child 集成。GUI、真实 profile、SDK Agent、Git 写入与提交均未执行。
