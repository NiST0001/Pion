# #40 GPUI 隔离首帧提交

同一个锁定离线 dev 二进制，通过仓库 `scripts/dev-native.mjs --diagnostics --binary …` 顺序运行两个新窗口。实际 Wayland socket `$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY`，Vulkan / NVIDIA GeForce RTX 5090，首帧目标均为 1714×1382。两窗均在实际首帧提交后由自身请求正常退出，诊断 launcher 均返回 0。

| CPU 单调时钟（毫秒） | 冷 | 热 |
| --- | ---: | ---: |
| 进入 `run_with_preferences` → GPUI app ready | 40.765 | 33.487 |
| 进入 `run_with_preferences` → 窗口 builder（包含 GPUI 窗口 GPU 初始化） | 1306.299 | 714.854 |
| 进入 `run_with_preferences` → 进入 `Renderer::new_shared` | 1466.997 | 801.604 |
| `Renderer::new_shared`（含 lens/frost 管线创建、资源初始化及验证） | 305124.716 | 973.488 |
| 进入 `run_with_preferences` → 玻璃提交返回 | 306671.961 | 1957.811 |
| 进入 `run_with_preferences` → 同 surface 玻璃 + GPUI 首帧提交 | 306680.508 | 1966.350 |
| 外部启动 launcher → 采集到首帧提交标记（含 Node/日志传输） | 306926.788 | 2384.104 |
| 外部启动 launcher → 正常退出 | 307039.994 | 2508.771 |

冷启动额外耗时集中在 `new_shared`：约 304.15 秒，约占这对样本首帧提交差值的 99.8%。隔离 NVIDIA `GLCache` 从空目录变为 `.bin` 与 `.toc` 各一，合计 1,684,926 字节；热运行从同一目录启动，前后文件清单与大小相同。这定位到包含管线创建的初始化段，并与驱动磁盘缓存有关联；未独立计量 shader 编译、单条管线、资源创建或缓存命中。每档仅一例，未清系统页缓存或重置驱动；冷启动末段观察到其他 Cargo 作业短暂重叠，本轮自身构建已在测量前完成。

`PION_FRAME_PROFILE=startup-once` 由现有 launcher 环境白名单传递，只允许无业务、无媒体的诊断窗口；`PION_FRAME_PROFILE=1` 的稳态采样保持原行为。探针略过显式激活，在成功绘制的 overlay 回调记录首帧提交；该回调在 GPUI 提交后、`queue.present` 前。退出延后到事件循环，沿原 GPU 与 Node shutdown 屏障收尾。未记录 `present` 返回、合成器呈现反馈或可见首帧；无截图、窗口管理器动作、模拟输入或强制结束，原有窗口未操作。未改变光学质量。

隔离方式：临时 launcher 根仅链接仓库原 launcher、runtime helper 及无业务诊断 sidecar；`node --preserve-symlinks-main` 令 launcher 从暂存根解析路径，避开工作树本地媒体配置，不修改 launcher 或 `main.rs`。冷、热各有唯一临时 HOME，并使用该 HOME 下的默认 XDG config/data；由于 launcher 过滤显式 `XDG_*_HOME`，共享缓存通过各自 `~/.cache` 指到同一私有目录。UI 偏好使用每个 HOME 内的独立空路径；Wayland 显示和 runtime socket 原样传递。无 SDK、个人 profile、媒体、认证或模型请求。

- 原始收据：`/tmp/pion-40-startup.TASWOW/{cold.log,warm.log,runner.log,measure.py,binary.sha256}`。
- 构建：`cargo build --offline --locked --manifest-path native/gpui/Cargo.toml`，退出 0，17.60 秒，日志 `/tmp/pion-40-build.rqiN8M.log`。
