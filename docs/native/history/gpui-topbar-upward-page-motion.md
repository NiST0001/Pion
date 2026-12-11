# 顶栏上射与切页恢复

## 本轮请求与实现范围

用户要求顶栏灯贴底边、只向上照亮玻璃，并恢复切页平移。保留已有未提交工作与历史层叠收据。

### 顶栏灯

- Oneiron 选中橙短线移到玻璃 3003 的实测底边，使用显式 `UpwardSegment`；媒体顶栏用 `UpwardRoundedTrapezoid`，梯形下底贴实测底边。普通灯保持原响应。
- Screen 反射按实际 receiver 截断：底边及下方贡献精确为 0。GPU kind + 0.25 编码上射，灯结构仍为 64 B；直视实体、clip、AA、颜色功率及 F12 覆盖沿原路径。
- Oneiron 保单灯，复用原 `ScalarTransition`，240ms 内滑移、变宽；快速换目标从当前显示位置接续。目标资格由按钮实际可见裁剪决定，行程沿外层顶栏宿主裁剪，支持首页／中间滚动组／设置之间连续移动。原亮度渐亮渐暗和所属退休门保持；选中项完全滚出或 UI 灯关闭时退休灯运动与源登记，文字反馈保持。

### 页面平移

普通页签此前直接切换，旧 Page 动效只覆盖设置 Composer 退场。本轮新增 `glass_window/page_motion.rs` 的 `PageMotion`，首页、普通／Bot 对话、设置分类及工作台单栏路由统一横向滑入 64 logical px／260ms。

- 复用持久 Entity，仅目标页参与布局，无旧页副本；离场即时退休，快速切换从当前显示偏移接续。
- 进入方向沿实际可见页签次序，拖排后继续使用当前顺序；顶栏固定。已有分栏保持尺寸，Dock 整体保持原位。
- 原宿主帧时钟驱动真实布局、prepaint、clip 和 hit，有限玻璃、正文重放及控件命中共用当帧边界。
- Composer `hostedPage` 退休旧设置独立纵向退出。减少动效、forced-colors、隐藏、拖动和 resize 即时退休平移。
- 原草稿、IME、导航 owner 守卫保持，无新 timer、线程、图像 pass 或业务请求。

## 限定验证与交接

本页记录源码契约、子代理限定收据及父级最终核验。

- `/tmp/pion-topbar-final.VY6iza.log`：限定 Vulkan GPU 回归 `screen_topbar_upward_emission_cuts_receivers_below_without_changing_direct_geometry` 通过；Oneiron 实测短线／有限源裁剪、滑移反向及减少动效回归通过。
- `/tmp/pion-topbar-existing-regressions.kgixfF.log`：灯转换与 64 B ABI、上射 tag、有限几何／clip、Screen 着色器及媒体梯形布局的所列回归通过；显式 hardware readback 的 `film_band_vulkan` 保 ignored。
- `/tmp/pion-topbar-cross-before.log` 复现实际 TopbarView 从 Home 进入页签滚动区时发光源归零；`cross-after` 对应日志为 `/tmp/pion-topbar-cross-after.log`，修正后实际预绘保持单灯，源起点 X 从 122 经约 173.5 到 225，灯下沿始终为 91 logical px。完整滚出与关灯均退出登记。该布局夹具为 680×480；其余尺寸与跨区域手感待实窗确认。
- `/tmp/pion-topbar-pages.z3NkzTZz/gpui-final.log`：9 项页面／顶栏定向回归通过，含拖排后方向、真实布局／裁剪命中、旧按压退休及保留编辑 Entity／草稿。`/tmp/pion-topbar-shader-final.log`：34 项 shader／光形检查通过、1 项显式 GPU 夹具保持 ignored，SPIR-V 核验通过。`/tmp/pion-topbar-gpu-final.log`：上射短线／梯形及逐层直视灯 2 项定向 Vulkan 核验通过。`/tmp/pion-topbar-build-final.log`：默认特性离线开发构建通过。
- 诊断窗口 PID 1333495 已核 cwd、exe/hash 和 1714×1382 同 surface 首帧，临时偏好原字节保持，归属在 `/tmp/pion-topbar-pages.z3NkzTZz/preview-confirmed.json`。新窗正常后核旧诊断 PID/cwd/exe/hash 与 compositor window ID，正常 Wayland 关闭旧实例 1188822，窗口及启动器实际退出。原业务窗口和配置保持；真实视觉、快速切页、分栏及 IME 实际矩阵仍待验。
- 用户此前层叠性能确认及离屏 GPU 收据各守原快照和尺寸；本轮上射／平移动效新增开销尚未测量。

原层叠实现、预算及验收范围见 [Screen 记录](gpui-screen-space-glass.md)，当前功能契约见 [功能约束](../../feature-contracts.md)。
