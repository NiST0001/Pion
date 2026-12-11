# Catalog host adoption

## 本轮已改

- `agent_client.rs::publish_reply` 将 `ProjectCatalog` response/rejection 纳入已有 `HistoryWake`；先投递原事件，再发合并提示。复用 guardian、原通道和原 GPUI owner pump，无新增线程、timer、transport 或轮询。
- `backend_workspace/owner_pump.rs` 在 reader 采用事件后立即 `tick` 续页，保持 reader 原真实 ticket／单槽。目录后台读取的 enable 仅取 interactive；移除 `Workspace.active`（随窗口活性变化）依赖，未改实际点击、写入及 IME 准入。
- `sidebar/tree/catalog.rs` 移除 `matches + from_catalog` 的全树销毁重建。保现有 project cwd Rc、worktree 实体、SessionKey route Rc、未变标题及 session Vec 存储，按真实变化更新字段；新增行追加，末页重排通过已有 index 就地交换，移除行精确回收。展开、选择及原 row invalidation 路径继续复用。
- 目录 Tree 沿 CatalogReader 已采用的 target 使用，移除重复 cwd/valid/absolute/path-set 和 finite/token 软件 proof；`session:{path}\0{id}` 路由编码保持。

## 跨 scope 接线已完成

- `glass_window.rs::wait_for_owner_pump` 移除四次 early budget 及常量。1000 连续 wake 均直接进入原 pump，原 timer 到期优先、通道关闭及无 wake 时的 timer fallback 保持；无新增线程或 timer。
- `CatalogReader` 在实际采用 page 后合并本地 `CatalogDiff`：项目元数据、dirty branch、真实更新／新增的 session 索引及新 branch cwd。旧行按内容比较记录，与 Vec 长度无关；Workspace 每次取走已合并 journal，经 Sidebar 门面交给同一 Tree 实体更新入口。原完整 API 供现有调用和测试使用。
- 普通 page 仅访问 dirty branch／row，保已知前缀、旁支、Rc 与 SessionMap 的原 route key。末页沿同一实体更新实现完整排序／删除，精确更新 entry index 和路径索引；root 对账改用 HashMap，移除逐 root 搜索及 Vec 前部移除。
- organizer 仅把新增 branch cwd 交给已有 `catalog_layouts`，现有 display organizer 保原 Rc；终页也沿新增 cwd 集合处理，避开全目录及未变 organizer clone。写入来源资格、原 scope／frame／IME 路径保持。
- Sidebar catalog 门面移除全变化 `project.retire_press()`，保仍有效身份按压，真实 row 退休继续复用 `retire_invalid_row_press()`。

限定计数回归覆盖 1000 source、每页一条 session，以及同 branch 的 1000 次追加。1000 source 的增量阶段实际 branch 更新访问 1000、row 比较访问 1000、新 route Rc 分配 1000；同一页旧行更新加新行后为 1001／1002／1001。末页反排／删除后累计为 2001／2002／1001，未重分配已有 route。计数为这些明确操作的次数，未声称全进程 allocator 或真实窗口延迟测量。

## 接线补齐后的验证

继续使用下述同一离线缓存，bin 定向 `catalog` 通过 42 项，1 项明确要求 synthetic stdio peer 的用例保持 ignored；另单独通过 owner-pump 1000 wake／timer 优先／断开 fallback、7 项 catalog Tree、最新点击及按压保留的 headless 回归。Reader 新回归以 1000 source 的逐条单 item page 采用并核 journal；既有真实字节装页回归继续覆盖 512 项外的大 page、旧行更新和最终排序。定向 diff whitespace 检查通过。

无 GUI／真实 userdata／Auth／网络／安装／提交；计数结果限 Rust 采用与 Tree 更新，完整窗口表现另验。

## 前批已执行验证

使用 `native/gpui/dev-runtime.local.json` 已有离线 Cargo 缓存：

- lib 定向 `thousand_catalog_receipts_reuse_the_owner_wake_without_timer_ticks`：通过。1000 synthetic response 逐项证明原事件与 wake 配对，无 timer tick；另覆盖目录拒绝及 closing 时仅停提示、保真实事件。
- bin pure `sidebar::tree::catalog::tests`：6 项通过。新增 synthetic 1000 单文件 publication，证明未变 root Rc／Session route Rc／旁支 Vec 存储保持；终段反向排序、删除及同 path 新 SDK identity 精确退休。沿原测试确认组织、目录失读、选择和草稿行为。
- 定向 `git diff --check`：通过。
- 初次未指定配置缓存的 `cargo --offline` 提示本机默认 Cargo registry 缺 `gpui-pre`；随后使用项目明确缓存完成上述验证，未联网或安装。

未操作真实 GUI／profile／Auth／网络／提交；未运行完整检查、构建或性能实窗验证。修改后复核 AGENTS 相关约定，父公共文档由父代理汇总。
