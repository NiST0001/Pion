# Pion UI：可组合背景

独立 Rust UI 库以 **场景 → 元素 → 渲染器** 组织背景。当前光潮为 `TidalPreset`，通用元素可独立组合；旧按钮、面板及界面事件保持移除，热更新暂缓。

## 文件职责

| 文件 | 职责 |
| --- | --- |
| `src/effects/scene.rs` | `BackgroundScene` 持有设计尺寸、底色、材质表、效果分组与缓存；`frame(seconds)` 接收宿主时间 |
| `src/effects/appearance.rs` | `Appearance` 共享 RGB、opacity、emission、softness、highlight；`AppearanceId` 为所属场景的稳定材质索引 |
| `src/effects/curve.rs` | `CurveTrack` 一次缓存采样点、切向与弧长；`CurveLayer` 配置宽度剖面、亮段、渐细与光带 |
| `src/effects/particle.rs` | `ParticleSystem` 批量持有轻量粒子，支持共享轨道或独立速度、循环寿命、边缘渐隐、闪烁和离焦 |
| `src/effects/fog.rs` | `FogLayer` 使用二维柔光团近似层次；`FogCloud` 按显式 seed/噪声尺度/数量一次构造云团，密度与漂移独立控制 |
| `src/effects/light.rs` | `GlowSource` 提供局部光源、光晕、亮芯及可选星芒 |
| `src/effects/geometry.rs` | 公共坐标与设计尺寸；视口按高度等比缩放、右侧锚定 |
| `src/effects/motion.rs` | 宿主 `Duration` 活动时钟，以及纯时间驱动的 `Cycle`、`Orbit`、`Pulse` |
| `src/effects/tidal.rs` | 光潮构图、配色、密度与运动配方，`TidalPreset::build()` 只构造通用场景 |
| `src/scene_renderer.rs` | 可选 GPUI `SceneRenderer`，只消费通用场景和元素 |
| `src/background.rs` | 实底 `background()` 与场景 canvas `scene_background()` |
| `src/mesh.rs` | 按场景材质数量建立色彩/alpha 批次，直接提交 GPUI 三角形与 GPU 二次曲线覆盖 |

`color.rs`、`effects/glow.rs` 和 `material.rs` 继续复用 sRGB 亮度、RGB 辉光及玻璃反光数学。默认 feature 仅启用纯数据/计算，`gpui` feature 启用绘制。

## 组合与参数

- `Appearance.opacity` 控制覆盖；`emission` 控制额外辉光、扩散与亮芯提亮。`emission = 0` 保留粒子/曲线本体及雾层覆盖。二者各自归一化至 `[0,1]`，非有限值按零处理。
- `softness` 控制柔化范围，`highlight` 控制亮芯提亮；RGB 辉光沿原 `derive_glow` 数学计算。曲线和光源的 `intensity` 为曝光前能量，与覆盖参数分开。
- `SceneLayer.enabled`、`SceneLayer.opacity` 控制各效果分组。opacity 逐图元相乘；合成阶段固定为 soft shadow → ribbon bloom → detail，并在各阶段按材质合批。任意 z 层和离屏整组透明度留后续扩展。
- 曲线/粒子通过 `Arc<CurveTrack>` 共享同一份不可变轨道；重排或隐藏曲线分组后，独立粒子分组继续使用原轨道。变更轨道几何或轨道运动配置时显式重建所属组合。材质通过 `appearance_mut(id)` 调节，常驻 Arc 场景可用 `Arc::make_mut` 创建局部配置副本并保留轨道共享。
- `FogLayer` 当前为二维/2.5D 近似；真实三维体积雾的密度场与 shader 属于独立后续能力。
- 所有元素接收显式活动秒数。窗口、真实时钟、可见性、偏好和帧请求统一归宿主，绘制过程复用已构造场景。

## 接入现有光潮

```rust,ignore
use std::sync::Arc;
use pion_ui::{background::scene_background, effects::tidal::TidalPreset};

let scene = Arc::new(TidalPreset::default().build()); // 初始化时常驻保存
let elapsed_seconds = 0.0; // 接宿主活动时钟
let view = scene_background(scene.clone(), elapsed_seconds);
```

自由组合示例见 [`examples/scene.rs`](examples/scene.rs)：直接创建曲线、附着粒子、雾与光源，设置图层覆盖和发光强度；只构造纯数据并打印摘要。`examples/materials.rs` 保留 RGB 材质样例。

`background::background(0xRRGGBB)` 提供实底。默认光潮配色位于 `tidal.rs`：底色 `0x101d25`、雾 `0x254859`、青 `0x3e91ac`、冰 `0xd5eef1`、金 `0xdcb98a`。宿主选择预设及调度位于 `native/gpui/src/background.rs`。

CPU 更新并提交顶点，GPU 执行栅格化、曲线覆盖和内建软阴影；全部 shadow 先于 path 提交，保统一 content mask。库保持零内部调度/IO/读回，沿用原依赖和 shader，无新增图片、字体或素材服务。

## 验证与许可

本次场景拆分编写了独立组合、轨道身份/宽度、覆盖与发光分离回归，并迁移原确定性/有限几何/循环/视口回归；仅静态复核，尚未运行构建、测试、类型检查或 GUI。默认预设沿用原配方，重构后画面和性能待验证。

重构前获准的离线构建、定向回归与 Wayland 窗口收据保留于 [背景记录](../../docs/gpui-ui-background-reset.md#本机定向收据2026-11-14)，仅覆盖所列旧 hash。系统偏好、高 DPI、完整遮挡、跨平台、GPU 时间及实际呈现继续独立。

库源码采用 [MIT](LICENSE)。独立分发须保留版权与许可声明，并核查 GPUI 等依赖的许可及通知；实际目标平台和构件另行审查。
