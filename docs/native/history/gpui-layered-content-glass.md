# 叠层内容玻璃与选择器外观

承接[统一顶栏与滚轮](gpui-shell-scroll-picker.md)。本轮清理常规 UI 的装饰蓝底，复用有限玻璃；真实主题 ID、F12 显式覆盖、背景素材、语法／业务状态色和色散偏好保持。

## 当前源码

- **代码**：fenced 代码块使用实测圆角 Raised；行内代码按当前 TextLayout 的 UTF-8 范围、换行、实际显现前缀与裁剪登记小块玻璃。保原排版、选区、链接、原文复制及渐显绘制回执。纯测量／预热沿无玻璃路径，强制色彩保静态可辨提示。
- **设置与通用控件**：设置主面共用 Base；输入、下拉、任务分区、子会话、辅助菜单和独立控件复用 Raised。权限／提问卡壳与答框、工具缩略图、历史预览、非 Oneiron 侧栏搜索与计数等同步清理蓝色铺底。现成 Input、Button、Scrollbar 保持原编辑、焦点与滚轮；交互亮度沿宿主时钟暖灰渐变，强制色彩保原实色。
- **模型与思考**：模型名、提供方／身份和「✓ 当前」分层显示；卡片保有限玻璃，出场副本也保原材质但仅作绘制。思考页区分当前值与拖动预览，真实档位的标签中心与标尺端点对齐；同一 Slider 节点支持键盘、辅助增减和数值写入，未确认档位可明确选择首档。点击模型／释放滑条沿原单次动作申请应用，成功保持展开与搜索，统一收起保选择；推拉、精准及平滑滚轮、草稿和 IME 保原契约。

## 接线与边界

- `native/gpui/src/controls/content_glass.rs` 按实际 Window、绘制代际和 scoped 预绘收集。真实 Popup 的延后预绘也在最终绘制前汇入；关闭、隐藏、失败、退出或旧代际退休。候选上限与 renderer 合计继续共守 64 项，优先保父面和较大可见面，幸存面保原序。库设置页通过共享 `p4_panel_style` 工厂请求材质，工厂只构造元素。
- 历史 Raised 从真实 transcript 子树取得 `TranscriptRaised`，保滚动 clip，再沿当前有效 Composer 3000 的有限轮廓让位。两侧和切角外露的历史玻璃继续显示；透射归属、反射、有限光段遮挡和直视灯共用该裁剪与正权子像素积分。Composer 内模型／思考 Raised 保原前方堆叠，popup 仍在后缀最后，重放计数包括全部提交的前景面。
- 最近 Raised 到一块独立普通 Base 复用有限入／出射、衰减与每层 Frost。Composer Raised 复用原正文源；像素内较高 popup 的未重放份额继续保普通绘制。常驻顶栏与源裁剪可证明分离时恢复准入，编码前再核实际裁剪；相交及未知保原回退。无新纹理、绑定、pass、线程或 timer，仍一次 lens／resolve，沿原 16 MiB 局部裁剪与 1 GiB 图像门。
- 本轮材质生产路径实际执行 prepaint；GPUI `.cached()` 的任意扩展控件登记重放未新增。现有输入内部缓存只承载其原文字。历史展示缓存的既有测量行为及其他独立验收项保原快照。

## 本轮验证

收据：`/tmp/pion-content-glass.J5bCW3/`。

| 范围 | 结果 |
| --- | --- |
| GPUI Rust | library 284、bin 506，共 790 项通过，9 项按原标记 ignored；`rust-final.log` |
| Shader／绑定 | 15 项通过，含 GPUI 正文去重 WGSL；`shader-final.log` |
| 有限描述符 CPU | 7 项通过；`layer-cpu.log` |
| Vulkan 硬件 | 3 个 exact 测试各实际运行 1 项并通过；`gpu-layer.log`、`gpu-scope.log`、`gpu-replay.log` |
| 合成 stdio | 显式 Node peer 的选择器集成 1 项通过，无 SDK／提供商；`status-peer.log` |
| 构建 | release GPUI／Node 与额外 offline／locked debug 通过；`build-final.log`、`build-debug-final.log`、`build-final-owner.json` |
| 静态 | `git diff --check` 通过 |

硬件测试使用 transmission-only 模块：覆盖 Raised＋Base 两段透射及独立 clip；历史玻璃对 Composer 中部／两侧／切角和部分像素的让位、普通模型 Raised、无 Composer、有限灯及退休；常驻顶栏的分离准入、正文重放、Raised 下的磨砂及真实 GPUI 去重片段。96×68 小尺寸验证覆盖这些像素事实，完整 Coarse R/W、实际窗口观感和性能继续单独验收。

headless 回归包含真实延后 Popup、历史 Markdown 与 Composer 控件的所属区分、UTF-8／换行／显现前缀、冷态与高对比退休、辅助数值动作及原推拉和滚轮。历史 fixture 仅模拟布局与绘制准入；实际平台可见性仍控制阅读回执、输入和预热归属。

早期编译／fixture／静态断言与混合像素失败日志保留。混合像素复核补上 Composer 源穿过下卡时的上方 popup 分界，最终像素按共同面积保 3/4 重放、1/4 原绘制。一次后台校验启动的工具超时停在 Rust 阶段；所属 wrapper／cargo 已核退出，另起最终校验，无该次 GPU 收据。最终结果仅以上表最终日志为准。

最终恢复了历史 fixture helper 的测试编译门并重建；原 `registered_session` 未使用告警保留。构件路径为 `$HOME/.cache/pion/gpui-migration/rust/target/{debug,release}/pion-native-dev`：

- debug SHA-256：`aabf680cf71d0edc61b41c56cd8b59aa9d8627600c9e545093b7c353ba312115`。
- release SHA-256：`c1768f406ac2b20909197a237e4b1de801e2bf87fb1332f2a2b4fc621b6241e0`。

最终限定验证与构建 owner 均已正常退出。本轮无 TypeScript／协议变更，未重复前轮 Node 单测／类型检查；此前收据仍归原源码范围。未启动或接管业务窗口，未操作真实会话／profile、认证或剪贴板，未发起业务提供商请求或发布。实际窗口待重启确认；旧 GPU unknown、离线依赖、usage-ledger、完整 R/W 与发行门保任务 #10，性能任务 #9 继续暂停。
