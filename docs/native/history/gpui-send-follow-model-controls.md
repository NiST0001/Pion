# GPUI 发送显示、末尾跟随与模型控件

## 本轮修改

- **发送期间的重复用户行**：SDK 用户条目已 append，历史先取得 entry ID，旧 live 行到轮末才取得相同身份，形成临时两行。现在由原 append 观察者确认同一消息对象、实际 entry 及所属来源后，提前向 native 显示发布副本；SDK input ID 保持稳定 live key，真实 entry ID 幂等接纳并与历史合并。同文独立发送各保一行。原 SDK start/end 继续用于业务、通知、轮次与账本，普通入口沿原行为。
- **显示隐私与后台归属**：副本构建前检查原消息及内容块的私有、redacted 和 widget 标记，复用历史过滤；原图片字节留后端。后台能力 epoch 更换后，以当前 backend/client/capability runtime 回执接纳实际 append，旧 STATE 缓存仅作可选佐证；跨域和迟到结果继续退休。计时 input ID 随白名单显示投影保留。
- **末尾抖动**：同一流式行重测时保留上次实测高度作为估值，避免增量到来后回到初始 96 px 占位。当前布局统一写跟随位置，接管时退休旧平滑轮滚目标；手动上滚退出，真实最新末尾恢复。预热回滚保新视口范围内仍可达的原位置，有新手势或跟随接管时保新状态。布局暂未收敛时保当前最新分支的明确 End／向下到底意图，可信测量后接管；旧页、换所属和随后上滚取消。向下输入优先使用同所属的实测尾部范围；预热恢复点在当帧可见行重测后按最终范围钳位。End 等待期间继续绘当前视口，尾部目标每帧至多补一行纯测量；持续同高增量可当帧收敛，跨距中间行保持虚拟化。
- **回到底部**：按钮与命中槽由 32 增至 44 logical px，常规材质改为中性半透明玻璃，保原 Button、键盘焦点、强制色彩及宿主时钟亮度渐变，并按实测 Composer／斜杠面板避让。普通动效模式沿渐变反馈，静态门保即时反馈。
- **模型卡片**：暖灰无装饰边框卡片只展示设置启用且 SDK 可用的模型，复用 `ProviderVisibilityStore.filterModels`。SDK 真实名称（含正常空格）进入卡片及搜索，可选名称失效时保精确模型身份。精确命令核对完整身份，提供商与模型 ID 内的斜杠保留，多匹配时保留手动选择。私有快照继续携带完整 runtime 集合，`models[].visible` 只控制显示，显式 `true` 才进卡片；精确 `/model provider/id`、子代理目录、认证和 SDK 可用性沿原语义。P4 主模型下拉同步过滤，可见性失读只影响列表展示。Node 与 Rust 须使用同一轮构件。
- **思考强度**：复用锁定 `gpui-base` 的 `SliderIndicator`／`SliderState`，只使用当前 runtime 支持档位。拖动／触摸移动仅本地预览，释放经原 `ModelAction::Choose` 单次提交；方向键、Home／End及辅助技术增减走同一真实动作。Slider 角色、ARIA 与键盘焦点处于同一现成组件节点。隐藏、裁剪、失焦、触摸取消及所属退休清预览；指针适配留在控件内，草稿、原编辑 Entity、选区与 IME 保持。

## 源码接缝

- 发送：`src/main/agent/{message-identities,live-session-state,agent-bridge}.ts`、`src/host/native/conversation/history-live-evidence.ts`。
- 滚动：`native/gpui/src/chat_view.rs`、`chat_view/{measurements,history_geometry_tests}.rs`、`backend_workspace/history_bottom.rs`。
- 按钮：`native/gpui/src/glass_window/history_bottom_style.rs`，沿原玻璃及导航请求。
- 模型：`src/host/{agent-service,native/business/models}.ts`、共享 `native-p4-models.ts`，Rust `backend_models.rs`、`p4_models.rs` 及原 Composer 搜索。
- 滑条：`native/gpui/src/backend_interactions/thinking_slider.rs` 与 `thinking_slider/tests.rs`；`backend_workspace.rs` 发布当前 model scope 的支持档位。

模型卡片与滑条继续位于 Composer 3000，沿同一局部重放源；此轮保持玻璃 shader、色散值与偏好。所有修改保留现有工作树成果，未提交或推送。

## 集中验证

验证复用已有离线缓存、临时数据及 headless GPUI，未安装依赖、启动真实业务、认证或向业务提供商发送对话。无真实 profile 写入、真实日志读取、系统输入／剪贴板操作或实际 GUI／GPU 视觉验收。

| 项目 | 当前结果 | 收据 |
| --- | --- | --- |
| TypeScript 检查 | 通过 | `/tmp/pion-send-scroll-model.1PJ0hV/types-final.log` |
| Node 八文件 | 280 通过 | 同目录 `node-final.log` |
| GPUI 库＋bin | 库 282、bin 478 通过，合计 8 忽略 | `/tmp/pion-send-scroll-model-rust.uG9voi/tests-final-reviewed.log` |
| `npm run build` | GPUI release 与 Node 服务构件通过 | 同目录 `build-final.log` |
| 额外 offline/locked debug 构建 | 通过 | 同目录 `build-debug-final.log` |
| `git diff --check` | 通过 | 最后静态检查 |

Node 八文件覆盖 live-user-append、live-session-state、message-identities、native-message-identity-scope、native-conversation、prepare、models 与 model-control。Rust 包含流式行高、跟随／预热回滚、未收敛 End、回底几何／中性反馈、卡片显示筛选，以及合成鼠标／触控／键盘分派到真实 WorkspaceRequest 和同节点 ARIA／焦点断言。增加含空格的名称、完整身份斜杠碰撞、实测尾部范围、最终预热恢复钳位、End 等待不空白及连续同高 delta 回归。headless 平台保持 Hidden，几何测试显式提供合成可见性；生产路径仍取真实窗口与裁剪。同步检查拆分后行窗 helper 的有界遍历。以上数量只计本次最终命令，早轮重叠结果各归原快照。

构件 SHA-256：

- debug：`c13a2fd75bb906abac9ac74a62d2f792f4b133abf956cd120594d24585e36832`
- release：`b07f6ad4bb371099e15e46bec9d69ffc47b887abddaf3e99fd3d2a14bd0e8bcb`

## 实际窗口与独立门

重新从开发入口启动后，仍需确认真实流式显示单行、底部跟随观感、卡片布局／设置联动及桌面 IME、读屏与支持档位的实际应用；本轮未重启或操作现有业务窗口。

色散性能工作按用户决定继续暂停。此前 Coarse 反射＋前景重放超时、standalone WGPU 离线依赖缺失、usage-ledger 独立失败及真实业务／发行门保持原状态，见[此前记录](gpui-workspace-interaction-glass-polish.md)。本轮通过范围限上表。
