# 连续调档、失焦保持与队列降噪

后续 #26 重开的前轮收据见[模型入口可靠性](gpui-model-picker-open-reliability.md)。用户最新明确决定见[模型业务简化](gpui-model-sdk-business-simplification.md)：冷面板只读，模型 setter 直接复用捕获的 SDK client，普通失败仅结束当次。原同域单槽、最后明确目标、焦点和 IME 改进保留；下文业务细节及收据归原快照。

## 本轮范围

- 清理普通 Composer 残留的队列未知、空队列和例行等待提示。源码未找到“会话状态未知”整句；实际残留来源为缺少队列快照时的“队列状态未知”。队列的未知／已确认空状态继续保存在原数据中，页头只显示已知非空条数。`QueueDetail.status` 可缺省，抽屉按详情存在性挂载，真实错误及取回恢复按钮保持；选择页仍沿原命令抽屉优先级。
- 模型／思考写入期间继续接纳明确选择。复用原单个 wire flight，未调用槽只保最后目标；A 收口后提交最后的 C，中间 B 退出。普通失败结束当次请求，可直接重选；已确认等于目标时省去重复 setter，已调用项零自动重试。
- `ThinkingScale.current` 保后端已读值，`desired` 保同后端已接纳的目标。滑杆显示拖动预览、松手交接值、最新目标、已读值；旧回执保持最新目标的显示。模型排队目标与仍在途的思考显示分别处理，跨页保最后明确选择，旧 input token 退休。
- 同次打开的快照 ID 或确认值变化保原 Slider 身份，仅真实支持档位变化时更新候选与旧命中。完整目录失读时，同后端 setter 回执的合法模型、思考及支持档位字段可独立采用；缺少／无效可选字段保原已核数据。已撤下的档位退出待发槽，已知模型和支持档位下的未知 current 仍可明确选择。
- 窗口失焦和 F12 等临时面板只暂停输入、退休手势与悬停，保原选择页、搜索 Entity、关键词、展开状态及停驻稿。Root 将模型展示归属与历史输入分开；恢复沿用户焦点意图。搜索 IME 收口期间详情留空，避免工具页提前出现；面板焦点由 Root 原 owner 收尾，Main 省去对捕获焦点的重复 blur。
- Esc／折叠、真实切换、缩窗和自然 IME 收口继续沿原路径；同会话模型／思考页切换保已接纳的最后目标，明确关闭或连接／会话／后端退休时清理未调用意图。真实 pending、草稿、附件／引用、权限、信任和迟到回执归属保持。

## 接线

- `native/gpui/src/backend_models.rs`：单槽合并、运行时读回、支持档位及 current／desired 投影。
- `native/gpui/src/backend_workspace{,/model_runtime,/status_controls}.rs`、`glass_window.rs`：原动作准入、实际请求串行及展示归属。
- `native/gpui/src/backend_interactions{,/thinking_slider,/picker_motion}.rs`：原 SliderState、单次松手交接、输入暂停与原宿主帧时钟。
- `native/gpui/src/composer_view{,/model_search}.rs`：搜索 Entity、停驻稿、IME 和抽屉生命周期。
- `native/gpui/src/backend_interactions/queue_drawer.rs`、`backend_workspace.rs`、`chat_view.rs`：摘要与真实详情分离。

当前阅读轮的工具筛选、全量活动数据及组折展状态保持，沿[所属记录](gpui-current-turn-tool-drawer.md)。玻璃、字形光、Frost、偏好和渲染预算沿原路径，本轮无对应光学修改。

## 验证

收据目录：`/tmp/pion-picker-continuity.IJjhm2/`。

- Rust GPUI library／bin：295 + 554 项通过，原 9 项 ignored 保留。
- 显式 synthetic stdio：`backend_workspace::status_controls::tests::workspace_status_pages_share_pending_reads_and_keep_writes_single` 精确运行 1 项并通过，仅临时 fixture 和本机 Node，无 SDK 或提供商请求。
- 回归覆盖连续选择合并、普通失败重选、跨页最后目标、支持档位更新／撤下、部分回执、未知 current 可选、已确认目标省调用、失焦／模态保持、焦点保留、IME 收口和无摘要时的真实恢复详情。
- release GPUI／Node 与离线 debug 构建通过，静态 diff 检查通过；最终结果见本目录 `complete.json`。保留原 `transcript_with_clearance`／`registered_session` dead-code 警告。
- 初始 headless fixture 的 typed Root 递归借用及 readonly 思考输入模拟 IME 的断言已修正；`round1/`、`round2/` 保失败，`round3/`、`round4/` 保中间通过快照，各自分账。

最终二进制：

```text
debug   $HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev
SHA-256 f5693119503e4e8033e9e77c794b1be304e63d72197ce3ee1822ff3f91e959f4
release $HOME/.cache/pion/gpui-migration/rust/target/release/pion-native-dev
SHA-256 683a3b531be0c8146797747c672c38a1e674b05afdbdaec4655667d9293af21a
```

未重启或操作业务窗口，未写真实资料、偏好或草稿，未请求认证、提供商或网络；本轮 Rust UI 与内部模型投影修改无新增 TypeScript／Node 业务源码，因此沿用原类型检查、Node、shader 和 GPU 收据，未重复执行。实际窗口、平台、完整 R/W、原始后端退出事故与发行验收仍留在任务 #10，FPS／色散优化保持暂停。
