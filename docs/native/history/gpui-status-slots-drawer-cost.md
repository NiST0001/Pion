# 状态字段固定槽与展开抽屉开销

## 状态栏折展掉帧接续

- 原先随每帧位移构建全部公开摘要按钮。抽出模型列表的 `controls/row_band.rs`，连续收起标题用 28 logical px 单行槽，仅为当帧可见标题构建按钮。已展开摘要、当前轮工具组按原顺序分隔行带，保自然高度。收起的工具组省去详情键统计和图片源收集。
- 三张重放贴图原先随 Composer 每一次改高重建。现由 `pion_ui::replay_atlas` 共算分配高度：含 Composer 的紧排总高向上对齐 256 行，补齐止于视口高，额外至多 255 行，三张合计按分配面积 × 16 B 核算。三源偏移、复制、Frost、采样和去重仍取当帧实测区域。分层 Screen 利用原 8×8 候选掩码、层级、深度及结构面足迹，在确定无玻璃的像素直接传递同帧下层颜色和 guide；边缘保四样本，媒体初层保原路径。
- 无窗口 GPUI 开发目标：1280×800、512 条收起摘要，15 个展开与反向位置，单次重绘中位数 7.47 → 0.16 ms，首个位置 21.72 → 8.86 ms。滚动内容高均为 18432 px，另验滚动后新标题准入和状态更新持位。首个位置包含字体等初始化，绝对耗时随环境变化。
- RTX 5090 无窗口 Vulkan，1728×1382、三轮共 48 帧，Composer 高 140–428、下层正文玻璃、模型卡、独立顶栏重放，模糊质量 3。实际线性 crop 纹理创建 48 → 12 次；首轮预热，余 32 帧含编码、提交和等待设备完成，中位数 7.15 → 4.86 ms，P90 8.29 → 5.84 ms。折叠、中间、全开目标字节哈希修前修后一致，中间位置往返相同。此为固定合成场景，和 GPUI 重绘分开测量；业务窗口帧率、交互手感与平台呈现另验。

## 此前记录

## 固定字段几何

`native/gpui/src/session_status_controls.rs` 将状态栏按内容无关的槽布局：宽栏的项目／构建／计划／YOLO／模型／思考等级分别为 124／46／46／24／176／84 logical px。原 Button 的默认 flex 与内边距在槽上统一覆盖，长名称只在自身槽内截断；未知值、YOLO 已知状态和 pending 共享同一预算。窄栏按可用宽度统一收拢，沿原点击、焦点、无障碍及 hover 时钟，无新增控件或灯。

实际 headless 几何回归覆盖宽／窄栏、长短模型与项目名称、`medium`／`max`／未知档位、模式、YOLO、pending 和 forced-colors，并核邻项 X／宽度、Tab 焦点、Enter 与鼠标激活。

## 本轮省去的工作

### 模型候选与出场副本

- `backend_interactions/command_drawer.rs::ModelBand` 复用既有行带模式，保 50 px 卡片、6 px 间距、完整滚动高度及原序。按当帧 prepaint 的真实偏移、像素对齐和继承裁剪，只构造、布局相交卡片；单个完整高度槽代替逐行占位子树。
- `picker_motion.rs::Presentation` 留存只读候选描述及匹配结果，实际候选、关键词、页或思考投影变化才重建。当前页和出场 `PickerCopy` 共用行带，出场页保持无动作、无焦点、无 SliderState。
- 原按压代际与焦点寿命分开。同页补发目录保稳定行句柄，屏外焦点可留存至滚回；真正换页、关闭或换所属退休。旧按压继续核代际与当帧命中。模型可访问名称将原搜索用 NUL 分隔符显示为 ` · `，搜索数据和动作身份保持。
- 4096 项 synthetic 目录在 124 px 孔径中仅布局少量可见卡片；回归核总高、滚到第 1024 项、旧按压拒绝、目录追加后的屏外焦点、出场页隔离和筛选后原生滚动夹取。该计数证明布局工作有界，未作 FPS 测量。

### 同帧玻璃正文重放

- `native/gpui-wgpu/src/transcript_replay.rs` 对实际 source span 生成一次有序 `(batch, crop mask)` 计划，实例上传范围、纹理绑定准备和编码共用；原编码阶段的三次 source batch 遍历合为一次。
- Lower／Topbar 分别只接收可能有贡献的批次。两带都无交集的 Path 批次同时省去顶点整理、上传和中间栅格化 pass；保留批内实例范围、Path 分组、混合顺序 Path 的完整 union 及每带原绘制顺序。连续实例范围中的空洞仍随原区间上传。
- 使用保守物理包围盒，包含 mono／LCD 描边、字形光晕、atlas 半 texel 边缘、阴影与 Path 采样边缘。变换字形、异常或其他未获认证的几何沿原路径，正文供体范围保持；普通 GPUI main 绘制沿原无 replay scissor 路径。
- 固定双带 Scene 的生产规划回归把计划绘制数从 16 减到 6，Path 中间栅格化批次从 2 减到 1；另核单带、原序、描边／光晕、变换、未知几何、阴影和 Path union。这些为特定合成 Scene 的工作计数。

## 保持的边界与待验

展开抽屉会扩大 3000 的实际正文重放和玻璃覆盖面积，原透射／磨砂重建仍按真实像素执行。本轮只移除可证的无贡献工作，未改变色散、磨砂、反射、采样质量、分辨率、DPI、光学偏好、双带 Frost、一次 lens／resolve、16 MiB 裁剪或 1 GiB 图像预算。无跨帧光学历史或生产读回。

工具组当前轮筛选、完整活动数据及折展保持。纯思考滑杆的 CPU 工作有界，静止展开时的 GPU 成本占比与实际 FPS 仍需当前窗口证据；本轮无旧／新 GPU 帧时或视觉结论。旧全 R/W 初始化超时、独立 test-support 离线依赖缺口及旧未知资源沿原收据，通用 FPS／色散优化保留原边界。

## 验证

收据目录：`/tmp/pion-status-width-perf.TSRi2e/`。

- GPUI library／bin：295 + 556 项通过，原 9 项 ignored 保留。
- 生产 replay 规划集成回归 3 项与字形 ABI／几何契约 1 项通过；字形硬件像素用例仍 ignored，本轮未运行 GPU。
- 原模型／思考 synthetic stdio 精确 1 项通过，无 SDK 或提供商调用。
- release GPUI／Node、离线 debug 构建通过；静态 diff 检查通过，结果见最终 `complete.json`／`delivery.json`。原 `transcript_with_clearance`、`registered_session` dead-code 警告保持。
- 初次回归的测试观测 feature 引用及浮点类型推导问题已修正，失败留 `round1/`。

最终二进制：

```text
debug   $HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev
SHA-256 e9f2fe988feff307102e5998e908daa2ee5c88379ec4fa2cfbc889c45a21844e
release $HOME/.cache/pion/gpui-migration/rust/target/release/pion-native-dev
SHA-256 bf0ae1ee0ad1df0af5d3d5a843dea5ff7e3e24993c134c0683fa4ddb0d0a472b
```

未自动重启或操作业务窗口，未写真实资料或外观偏好，无安装、联网、认证及提供商请求。新增源码限 Rust UI／GPUI replay，TypeScript 业务、shader 与光学公式保持，沿用各自原快照收据。实际开合帧耗、GPU 像素、IME／平台和交付仍待独立实窗验收。
