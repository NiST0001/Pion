# GPUI 开发构建热路径优化

## 变更范围

`native/gpui/Cargo.toml` 对 `pion-native-dev`、`gpui-pre`、`gpui-base`、`gpui-pre-wgpu`、`taffy` 定向设置 dev `opt-level=2`；原 `pion-ui=3`、raytrace=2 保留。实际 Cargo artifact 的五包 profile 已核对：opt2、debug assertions 与 overflow checks 均开启。根 dev 的 debug=0 保原，其余依赖维持原级别。

本轮产品运行逻辑无改动：shader、分辨率、采样、字体与编辑/IME 源码、灯及宿主帧时钟、队列深度、提交与退出屏障沿原实现。无切 release、fast-math、依赖更新或安装。首次重新编译受影响构件，后续沿原离线缓存。

## 实窗方法与关闭

测量仅在 `/tmp/pion-dev-hotpath.uoAu6bhr/` 的隔离副本。两份普通 dev 构件共用源码与埋点，仅五包优化级别不同；固定当前有序截点/source112 shader，单套 optics 管线。使用代码生成的 SDR 壁纸，未读取真实偏好、素材、会话或认证源。

最初获准的 baseline 窗口全程失焦，192 条原始记录及正常退出保留在 `logs/window-baseline.{log,exit}`，作为无效测量排除。optprofile 窗口取得有效前台样本。用户另批准一次 baseline 补测及仅新诊断窗置前；补测前核对实际 PID/exe/cwd/hash，niri 窗口 PID 一致，置前动作与实际退出记于 `logs/window-baseline-retry.focus.jsonl`。包装脚本首次因执行权限在 exec 前失败的日志独立保留，未产生额外窗口。

最终有效顺序为 **optprofile→baseline 补测**。各有32预热＋160正式 active/visible 样本，目标1714×1382、DPI 1，22灯、2临时玻璃。注册几何指纹相同，灯沿原时钟运动，并未冻结至相同 pose。两窗各192个 CPU/GPU/host/core/HAL 记录完整关联，查询 skipped/pending/retired 均为0，实际退出码均0，Node stopped、实际 exit 和 stdout close 已观察。

## 结果

单位 ms，p50 / p95；主表各160帧，连续返回间隔各159个：

| 指标 | 原 dev | 定向 opt2 |
| --- | ---: | ---: |
| GPUI CPU scene 构建 | **5.896 / 6.681** | **1.589 / 1.978** |
| request-layout（含子调用） | 1.633 / 1.979 | 0.502 / 0.645 |
| prepaint（含子调用） | 2.266 / 2.754 | 0.505 / 0.650 |
| paint（含子调用） | 1.578 / 1.971 | 0.447 / 0.592 |
| GPUI 前景准备/编码 CPU | 1.475 / 2.002 | 1.465 / 2.064 |
| underlay CPU 总计 | 2.078 / 2.410 | 2.133 / 2.583 |
| GPU optics | 4.675 / 5.116 | 5.124 / 5.453 |
| Host present 调用 | 5.621 / 6.324 | 6.240 / 7.003 |
| Vulkan present 调用本体 | 5.446 / 6.169 | 6.036 / 6.800 |
| scene 构建开始→present 返回 | **15.958 / 17.151** | **12.476 / 13.595** |
| 连续 active 的 present 返回间隔 | 17.063 / 21.074 | 15.989 / 17.892 |

CPU scene 构建 p50 下降 **73.05%（4.307 ms）**，嵌套布局/预绘制/绘制分别记账。场景开始至返回 p50 本轮观察下降 **21.82%**。GPU 与驱动呈现本轮反而较高，原样列出；顺序窗口的灯姿态、外部负载及调度仍有变化，未将这些列归因为编译级别的改善或退化，也未将 CPU/GPU/present 叠加求 FPS。

这是一组同源码顺序窗口对照，支持开发入口前景 CPU 成本明显降低。采样止于 present 返回，显示 FPS、合成器延迟和真实输入到显示时延仍待独立取证。插桩同所在 crate 一起优化；无全帧像素逐位、真实业务/长历史、跨平台或本轮实际 IME 操作结论。

## 丢弃与暂缓的候选

- 精确正Z法线的有限灯 lobe 简化仅留 `/tmp/pion-flat-lobe.DjhFm6mr/`。普通尺寸 headless 重建 p50 慢0.89%，重场景慢0.57%，后者有少数反射像素差1个 half-float ULP；实际 GPU finish 后逐位断言失败，退出101。候选未合入。近邻 ULP 与首轮等待超时分别保原收据。
- style/material 重复上传可能减少 staging 调用，但 style 内灯覆盖跨度会随动画变化，实际命中率与收益尚未测定，本轮未新增缓存或更改接受门。

## 构件与回归

普通产品已从实际工作树离线锁定构建，独立于测量源码：

- `/tmp/pion-gpui-hot-product.cNghntla/pion-native-dev`
- SHA-256：`1761b785ff8ef96fbf22312fd14d45f98e25032509ed201ff517a3322e33ead7`
- `receipt.json` 核五包实际 profile、源码/锁指纹；`embedded-wgsl.json` 核三份产品 WGSL 字节均嵌入。旧两条 dead-code 告警保留。此产品构件未另开窗口或替换业务实例。
- 工作树页签键盘定向回归通过；测量准备时另有纯滚动与页签回归。构建/CPU 回归与实际窗口成本收据分别保范围，业务与完整视觉验收继续保门。

原始测量、逐帧关联、排除理由与全部分位数：`profile-{baseline,optprofile}.json`、`profile-summary.{json,md}`、`parse-profiles.py`、`parse-profile-run.py`。正式门核实际退出、完整关联、160个有效样本与必要指标完整；保全部慢帧与 raw/focus 记录。

日志 SHA-256：

- optprofile：`e7a21b1c6758f1c7691c6f810f6a5885905b5e8d554cb89e270ca00fb924d739`
- baseline 补测：`8f198dec3ee199344978f1f57ded9a60f9b541c9614537d8d87e842442920a88`

本轮源码与文档未提交，既有未提交成果、原偏好及旧未知资源保持原样。
