# Catalog → Tree 分组迁移消费核验

## 当前结论

Reader 已在 `project_catalog.rs::Scan::move_branch` 实接跨代 owner 迁移，并在迁移当页发布 `CatalogDiff.reconcile = true`。新增集成回归走真实 Reader 刷新、G1 收发、dirty journal 和 Tree 采用链；原有七项 Tree case 保持。未发现新的 Tree 消费缺口，生产源码保持原样。

原只读审查发现：`CatalogTree::update_diff` 的局部分支只更新名称和行，所属项目变化须经 reconcile 进入既有 `CatalogTree::update`。当前 Reader 接线已覆盖这条路径；原先“Reader 拒绝跨代 owner 页”的结论由本次实现与运行收据接续。

## 本次真实测试范围

独占修改 `native/gpui/src/sidebar/tree/catalog/tests.rs`，追加 `reader_refresh_hands_branch_ownership_to_tree_without_rekeying_sessions`：

- 使用独立临时目录中的合成 Node peer，只实现 G1 握手、`project.catalog` 元数据响应及正常 stopped；以生产 `ReadOnlyOwner`、`CatalogReader::tick/observe/refresh/take_diff` 接入 `Tree::apply_project_catalog`，最终复用 `CatalogTree::update`。全程未手造 CatalogDiff，也未跳过 Reader 页校验。
- 三代真实刷新：`/fixture/linked` 先归 `/fixture/project-1`，再独立归 `/fixture/linked`，最后回原项目。两项目行始终存在，新项目预先折叠。
- 迁移的首个非终页即断言 reconcile 与 Tree 变化；核 worktree.root、两个 root.branches 的准确归属、原 SessionKey 的 cwd/route Rc、选择及 exact target 保持。后续终页继续经 Reader 完整采用。
- owning project 的收放控制会话可见性，另一项目收放保持该会话可见性；迁入已折叠项目后实际 row plan 隐藏，回原展开项目后恢复。
- 第四代等价资料刷新保持 Tree unchanged 及 row-plan Rc；核现有 `session_activation_enabled`、`target_contains` 两个纯资格谓词。这里覆盖有效行按压所依赖的资格与投影保持，未构造命中或声称执行 Sidebar 指针事件。
- 第五代同路径真实 SDK ID 替换，在非终页就退休旧 target/key/选择和旧行资格；第六代完整健康空会话扫描退休 replacement，保项目与分支。
- 最后等生产 owner 正常 close_observed，核 is_pending=false，再清理本测试临时目录。

## 定向运行收据

复用 `native/gpui/dev-runtime.local.json` 的既有 Cargo/Rustup/target cache，显式使用本机 Node 与新建临时目录：

```sh
cargo test --offline --manifest-path native/gpui/Cargo.toml \
  --bin pion-native-dev sidebar::tree::catalog::tests \
  -- --include-ignored --nocapture
```

最终结果：8 passed，0 failed，0 ignored；原七项及新增一项均执行。首次接线运行后仅补另一项目折展断言，再执行同一 Tree 模块，最终结果如上。`git diff --check` 另作静态核对。

本收据限 Tree 模块与隔离 G1 元数据链。未执行真实 GUI、真实 profile、SDK Agent、Git 写入、网络、安装或提交；未执行额外完整构建、全仓测试或类型检查。生产 Reader 原十项与默认构建沿父任务已有收据，此处未重复执行。

## 现成消费与身份约束

- Workspace 按 revision 取 diff，与同轮 snapshot 交 Sidebar，再交 Tree；active cwd 不筛掉目录归属变化。
- 完整 update 以 project cwd 复用 roots、branch cwd 复用 worktrees，修正 worktree.root 并重建 root.branches。
- `SessionKey::Backend.project` 保存 branch cwd；owner project 变化时原 session cwd/route Rc 可继续复用。
- 生产 Sidebar 随后沿 `retire_invalid_row_press` 核实际可交互投影；迁入折叠项目按原资格退休按压。
- Organizer 按精确 branch cwd 持有；本次 owner 迁移维持 branch cwd，沿现有 organizer scope。新增回归未扩展到 organizer 写入、真实 Root 输入或跨 cwd 会话迁移。
