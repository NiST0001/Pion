# 安静状态、直接 YOLO 与文字反馈

## 用户决定与当前行为

- Composer 页头保原槽空白，移除空闲、核对、未确认、等待收口及通用后端失败等常驻文字，未来 LOGO 由用户另行提供。原活动记录、命令结果和实际错误留详情／显式 `/debug`；业务状态、稿件保护和零自动重发保持。
- 模型／思考抽屉只保静态标题和选择内容。正在请求、失败或刷新时保上次显示候选；原操作槽只停提交，列表高度、滚动、行身份与文字基色稳定。行渲染 ID 与请求 token 分开，实际动作继续核原 token／selection。思考等级缺值时省去附加文字，辅助技术仍有控件名称。
- YOLO 为固定槽图标，保简短 tooltip、焦点和开关语义。明确 `/yolo`、`/yolo on` 直接开启，`/yolo off` 关闭；图标及能力页沿同一原服务执行。原协议 `confirmed:true` 由这次明确动作携带，额外启用确认行退出。deny、信任、实际 pending 与所属运行时保持；计划退出保其原范围。
- 匹配的模式 setter 回执直接更新 mode／YOLO 缓存，隐藏面板也保该真实结果；旧 State／mode 读只退休采用资格，原 wire flight 等真实收口。省去先清空元数据、再读回的闪烁。模式命令的原稿检查直接读取所属编辑器回执，避免自己的在途槽反向作废原意图。
- 顶栏选中标题只渐亮至暖白，离开渐暗，快速反向续接当前显示亮度；橙色下划线保持原有限灯。选中标题无新增灯或 halo，原长按拖动路径保持。
- 发送／开始对话文字与两端图形共用 160／220 ms hover。原 mono／LCD atlas 提供温白字芯、暖橙柔边及原黑描边；实际标签 clip 经同帧 prepaint 送到 Root，半可见字形保其裁剪内光效。离开、隐藏、失效和退休撤去 scope；强制色彩关闭 glow，减少动效即时切换。发送、停止、IME 和键盘动作保持。

## 渲染边界

字形 uniform 从 48 B 增至 64 B，标题与发送 scope 独立；GPUI 正文去重的 32 B 参数保持。保原绑定数、atlas、纹理和 pass，无新增场景字形灯、全帧 Bloom、读回或计时器。SVG 图标与彩色字形旁路，普通文字与标题的原黑描边／alpha／裁剪保持。

## 本轮验证

收据：`/tmp/pion-quiet-status-glyph.Q4m2sN/`。

- offline／locked GPUI Rust：库 295、bin 542，共 837 通过；原环境相关 9 项忽略。
- Shader 校验 17 项通过，覆盖 mono／LCD 入口和 64 B ABI；字形 uniform／几何 CPU 合同 1 项通过。
- `gpu_mono_outline_real_shader` 显式运行一项通过，Vulkan RTX 5090，离屏合成 atlas；覆盖发送字芯、柔边、保黑描边、裁剪边界、scope 退休及非字形旁路。该像素收据限 mono，LCD 保源码／shader 校验范围。
- `npm run build` 完成 release GPUI 与 Node 构件；offline／locked debug GPUI 构建完成。`git diff --check` 通过。
- TypeScript／Node 业务源码本轮无修改，未重复执行类型检查和 Node 回归；上轮收据保其原快照。

中间编译接线与旧断言失败保留在 `round1/`、`round2/`。最终 `complete.json`、`gpu-complete.json`、`build-complete.json` 分别记实际结果；旧测试保留空闲／波形行为所需数据，常驻文字移除与原诊断活动动效分层。

```text
debug $HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev
SHA256 2989fe0579df43c4ba1d973efd34351decdf119fdf9448a50a2aad102a4c6d8d
release $HOME/.cache/pion/gpui-migration/rust/target/release/pion-native-dev
SHA256 8a3edf1ef74f7958eb25619e1ce220969e8afe91bbe086c0ac180c5025e1b6f3
```

保留 `registered_session`、`transcript_with_clearance` 和 `SliderPaint.confirmed_level` 的 dead-code 提示。未重启业务窗口、执行桌面输入、截图或修改真实资料／偏好；无认证、提供商、模型或收费请求。实际窗口效果、完整 R/W、旧退出事故、独立依赖与发行门沿原任务；FPS 工作继续暂停。
