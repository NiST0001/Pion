# 状态抽屉按当前阅读轮次展示工具

## 行为

- 工具抽屉与跳转条共用一次 Composer 可见上沿的 nearest-user 几何采样：部分露出的用户行、长回复上方的屏外开场用户均沿原规则。
- 同一采样分别产生跳转条的真实 SDK ID 和工具组的私有 user render key。SDK ID 回填前的 live 用户、只有一轮或没有绘制跳转条时，工具区域仍按真实用户 key 关联；同正文的不同输入独立。
- 当前轮无调用时工具区留空，首个用户前的无归属工具组保持隐藏。完整活动数据继续保留，公开思考摘要、队列、命令结果沿原范围。
- 同 viewport scope 的测量空档保上次仍唯一存在的用户 key；实测空、退休、换会话和 A→B→A 清除。旧按钮按压及动作失效，退出轮次的图片预览隐藏；各组折展状态保持，历史行内图片沿原局部展示状态。

## 接线

`backend_workspace::project_tool_groups` 原样携带已有 `ToolActivityGroup.user_key`。`Group` 仅在显示端筛选，全量组继续参与实际 call ID 的折展匹配；匹配按 user key 分桶，保桶内最早未用规则，避免不同轮复用相同 call ID 时串用状态。

正文 paint 写同帧样本，沿已有 post-paint 帧交接局部通知 `BackendActivityBody` Entity。轮次变化无需重新发布正文、重建阅读视口、重开渐显或读取历史。图片 atlas 随实际当前内容更新；原请求、权限、正文及阅读 RPC 保持，无新增线程、timer 或业务请求。详情按钮省去全会话活动总数，保展开／收起语义。

## 验证与交付

收据：`/tmp/pion-current-turn-tools.N8q6mL/`。

- offline／locked GPUI Rust：295 库项及 545 bin 项，共 840 通过；原环境相关 9 项忽略。
- 定向源码回归覆盖共享采样、贴边／部分露出、无 rail、live key、同正文不同轮、空工具轮、测量空档、重复 key、换会话、旧动作退休、跨轮重复 call ID 与真实投影归属。
- release GPUI／Node 构件与 offline／locked debug GPUI 构建通过；`git diff --check` 通过。
- `round1/` 保留旧空态填充断言失败；当前空工具区域保安静留白及原焦点／布局。未新增类型检查、Node、shader 或 GPU 运行，本轮 Node／协议／光学源码无修改。

```text
debug $HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev
SHA256 4f8ec5ce4bc09a2fe67a1ca8607f43db267992de4c56b1874bd67d1558695141
release $HOME/.cache/pion/gpui-migration/rust/target/release/pion-native-dev
SHA256 26fa99769830fe009cdf651c23a2273d6e2a6fd4710c9f45a9006d69107dd519
```

保留既有 dead-code 提示。业务窗口保持原样，无真实资料／偏好修改、桌面输入、截图、认证、提供商或收费请求。实际窗口／IME及既有退出事故、完整 R/W、依赖、平台与发行门沿原验收任务；FPS 继续暂停。
