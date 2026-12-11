# 分隔条关闭箭头反光贴面修复

## 原因与修改

竖向 16／横向 14 logical px 分隔条沿临时玻璃正面 Z=0.295；关闭箭头此前沿公共灯面 Z=0.495。窄条倒角的倾斜法线与较大间距共同放大镜像位移，旁边玻璃出现游离红斑。实测 XY、轮廓和 clip 保持原值。

- `dock_view.rs` 将箭头灯置于本块正面上方 1 logical px；原端点、线宽、功率及 160／220ms 渐变保持。
- 共享 `UiLightShape::MountedSegment` 复用 Segment 形状、裁剪与均匀亮度；64 B GPU 记录沿 kind 2.5／负 profile 保存实际灯面 Z。
- Screen 反射、直视与前景遮挡共用 `direct_light_plane`；上射标记仍为 kind +0.25，Composer 与顶栏挂载保持。
- 无新增 pass、纹理、线程、timer 或业务请求；现有材质与灯光偏好保持。

## 本轮收据

复用现有 Cargo 缓存、离线 locked 执行：

- Raytrace 挂载与编码定向回归、Screen shader 的 Naga 解析及验证通过。旧 Composer 断言同步当前 `incident` 局部变量，原接收朝向检查保持。
- GPUI 箭头几何、跨视口高度、双向渐变及分隔实测布局／移动／退休定向回归通过。
- GPUI 开发二进制构建通过。
- 显式 Vulkan 硬件 480×240 GPU 对照通过：横、竖分隔条均有正反射；所有玻璃外红反射为零，邻近玻璃红反射总量低于条内的 5%；原高灯面对照的邻面反射高于贴面结果，确认夹具覆盖原症状。
- 诊断预览 PID 96798 已核 cwd、exe 与构件 hash，收到 1714×1382 常规材质首帧提交；灯光／反光显式开启，偏好保持。启动日志 `/tmp/pion-divider-mount-preview-sdSPia.log`。原业务实例沿自身生命周期，本轮未向其发送操作。
- `git diff --check` 通过。

GPU 对照仅覆盖上述小尺寸与参数。实际业务窗口悬停观感、不同 DPI／全局边宽和性能仍待用户实窗确认；本轮无截图、系统输入、认证或提供商请求。
