# 第二批接线：GitService 与实例容量

本批独占 `src/main/git-service.ts`、`native/gpui-wgpu/src/wgpu_renderer.rs` 及对应隔离回归；保留开始时已有的 renderer 改动。已读 `final-git.md`、`final-render-format.md`、AGENTS 和功能约束相关 Git 章节。未改共享台账或其他 owner 文件。

## GitService

- `stagePaths`／`unstagePaths` 从整仓 `assertSnapshot` 切到明确 paths 的 porcelain pathspec；root、真实目标状态、原路径表示及原 Git argv 保持。无关 unstaged 文件的字节、index fingerprint 或整仓 snapshot revision 退出这些操作的前置依据。
- `getDiff` 同样只读取明确文件的状态与 patch，供原生 selection adapter 重读完整 patch 使用；省去其内部整仓 status／全部 unstaged fingerprint。已有完整 status ID 作为显示关联继续复用；同一基线的目标 patch 变化生成新差异身份。
- hunk／line 操作保存服务实际显示的完整目标 patch，以同一目标、scope、差异身份和实际 patch 字节核选中行；仅重读目标 diff。保原 filteredPatch、reverse patch、`git apply --check`、实际 apply 和 guard。stage／unstage／discard selection 均沿这一目标依据，无整仓 revision 相等前置。
- 写命令成功后的全量显示刷新失败局部结束：返回上次完整显示（尚无完整缓存时返回目标状态），退出失败缓存，保留 Git 写成功事实；该回落为显示快照，后续显式刷新仍走原读取。实际 pending／shutdown 与外层真正 mutation lane 保持，未引入自动重发、force 或新并发框架。
- 整文件 discard、commit、冲突／continue／abort 原契约未动。`getStatusInternal` 仍服务完整审查和这些原操作。

### 外层交接

本批源码范围外仍观察到：`src/host/native/business/git.ts` 约 118 行在 ordinary stage／unstage／applySelection 分支之前统一调用 `ports.git.getStatus(cwd)`。这一外层读取仍会进入完整 fingerprint；需其 owner 将普通目标写提前分流，或复用明确捕获的显示。此处仅记录，未越权编辑。`git-source.ts` selection 内部的 `options.git.getDiff` 已随本批服务实现改为目标局部读取。

## 实例容量

- 删除 renderer 的 `MAX_INSTANCE_BUFFER_SIZE = 256 MiB` 和 texture／storage 两处 `.min`。
- texture 容量沿实际 `max_texture_dimension_2d² × 16`；storage 沿实际 `max_buffer_size` 与 `max_storage_buffer_binding_size` 较小值。初始 2 MiB 分配策略保持。
- 原字节／索引算术与真实设备拒绝保持；Screen、atlas、玻璃、灯、ABI、宿主帧钟均未改。

## 实际验证

- 新增纯 mock `tests/unit/git/git-service-targets.test.ts`，8 项通过：目标 stage／unstage、三种 selection、目标 patch 变化、无整仓刷新时差异身份变化、实际 pending shutdown。Git 进程完全 mock，无真实 Git 写入。
- 原 `git-service.test.ts` 中的隔离 diff mock 从全仓 status spy 调整为目标 status spy；该旧文件含真实 Git workflow，本批未运行。
- Rust 临时纯 compiletest 从当前 renderer 提取两处实际容量表达式，使用 mock device limits，经 `rustc --test` 编译执行，2 项通过：8192 texture 对应 1 GiB，storage 实际较小设备额度为 512 MiB，均超过旧软件门。该验证只覆盖容量表达式，未编译整个 WGPU crate，临时产物已回收。
- 指定源码与测试 `git diff --check` 通过。

未执行 GPU、GUI、SDK、真实 Git 写、用户资料读写、网络、安装、全仓构建或类型检查；无发布／提交。现有历史收据保持原快照范围。
