# 顶栏下沿窄带倒影与 Pi 打开路径对照

## 顶栏下沿

用户提供 2057×118 截图，并确认从当前工作树 `./dev.sh`／`npm run dev` 启动。旧 Electron CSS 的底边线排除；当前常规 GPUI 顶栏、Root、Dock 和焦点路径未找到独立白色描边。

CPU headless 使用真实 `gpui_base::Root → RootView`。普通工作区、首页、设置、Composer／顶栏焦点以及活动／失焦状态，在缩放 0.875、约 2057 物理像素宽的下沿区域，只有 alpha=0、四边宽度=0 的重放标记，无可见 Path。白边正对照能捕获相同位置的实际可见 Quad。证据：`/tmp/pion-topbar-scene.yPhVCv/summary.txt`、`fixture-wide-0875.txt`。

下沿吸附物理 y=80，最后内侧像素中心 y=79.5。3003 的后壁倒影 W 在此处投影约半像素宽，是强候选；亮度及 T/W 分量仍缺实际像素归因。用户批准仅收掉顶栏下沿窄带后壁倒影，保倒角形体、透射、灯光反射及其他玻璃；随后已验收白线，保持该调整，无新视觉改动。

实现仅在 `lens_rear_footprint` 的直边 W 积分中，省去 Oneiron、3003、Y 轴负侧这一份额（屏幕向下对应世界 -Y）。复用现有 Oneiron 标志，无新增 uniform、材质参数、偏好、pass 或遮盖层。3003 的上边／侧边、其他玻璃及非 Oneiron 路径保持；实体边宽、SDF／法线、Frost、透射 T、有限灯反射 R、直视灯及显示 AA 保持。

相关源：`native/raytrace/src/shaders/lens_optics.wgsl`；回归从实际 WGSL helper 的 Naga 表达式枚举实例、Oneiron 标志、轴和侧，核仅该侧退出，并核透射专用生成模块没有该 helper。

像素验证限制：`/tmp/pion-topbar-pixel.L5fWNK/` 的硬件探针在未返回像素前被 SIGTERM，GPU 实际完成缺凭证，后续未重跑硬件。软件隔离见 `/tmp/pion-topbar-swift.Re2UFv/output/summary.txt`：SwiftShader 通过 CPU-only 准入，R/W 初始化报 `SPIR-V ID overflow`；T-only 在读回 poll 后 SIGSEGV，无完成回执。两者均无有效 PPM，相关记录保各自范围。上述探针各保原失败记录；白线观感由用户另行验收。

## 窄带 W 调整的离线验证（历史）

收据：`/tmp/pion-bar-open-audit.8nN9Bb/`。

- 18 项 shader 回归通过；实际 WGSL 谓词的 40 组合只省去批准的单侧。
- 反射缓存／未缓存／仅透射模块的 CPU 绑定矩阵验证 1 项通过。
- `scene::tests::` 11 项通过，几何、当前／rest、侧栏接合和倒角投影沿原值。初次 `scene_tests` 路径名筛选命中 0，记录保留，仅实际模块补跑计为通过。
- GPUI Release／Node 构建及离线 Debug 构建通过。本轮未改 Node 或 Rust 应用业务逻辑；前次 201 路径收据之外仅文档、光学 shader 和对应测试变化。
- 新 helper 的首次测试解释器未覆盖 Naga 短路产生的 local Load，失败日志保在 `round1/`；当前谓词用 `all(bool4)`，实际 IR 真值验证通过。

构件 SHA-256：Debug `dce2442b51d9b83c715f564b29695991c92499115b722d4dac97ac9ee1b3734d`；Release `798156dd801e4adb26cd41f3b31771eb23fc476d54cbeff55221ef4c39a1ef8a`。像素／实窗限制沿上节，普通工作区及真实资料未操作。

## 为什么 Pi 打开更快

### 实际版本和首屏路径

- `/usr/bin/pi` → `/usr/lib/node_modules/pi/packages/coding-agent/dist/bundle/cli.js`，Pi 1.8.0。
- 当前工作树 SDK 1.4.0；已安装 Pion 的 SDK 1.5.2。均只读核对，没有启动 CLI、Agent、认证或模型。
- 三版 SDK 都会解析完整 JSONL，并构造当前分支。Pi TUI 首次聊天渲染用 `buildContextEntries()`，按末次 compaction 取摘要、保留段及其后条目；无压缩时覆盖整个当前分支。完整树视图按需构建。
- 当时 Pion 历史取 `getBranch()`，保留压缩前正文，整分支跨进程投影／传输／关联／索引完成后才原子显示。后台线程修复保界面响应，首屏仍等完整分支。

同一份有 compaction 的合成文件：SDK 分支 12,001 个物理条目，Pi 渲染输入 41 条（摘要 1 + 保留 32 + 后续 8），Pion 仍处理完整分支。三版结果一致。计数证据：`/tmp/pion-pi18-firstscreen-run.mVpd10p8/`；复现脚本：`/tmp/pion-pi18-firstscreen.kLpX4JD8/reproduce.sh`。这里是输入条目数，实际终端换行、paint 和首屏时延另行测量。

### 同一合成 JSONL 的阶段实测

`/tmp/pion-open-vs-pi.nBOFKC7e/` 保存脚本、构建输入、逐块数据及插桩记录。文件 28,141,912 B，v3、12,000 条，每条 2,048 个 ASCII 正文字符，无压缩、工具、图片或 live。Node v26.14.0、工作树 SDK 1.4.0，三次独立运行，未清 OS 文件缓存。单位 ms：

| 工序 | 三轮范围 |
| --- | ---: |
| SDK open + getBranch + buildSessionContext | 41.9–43.7 |
| 真 Bridge + Reader 冷首块／完整准备 | 95.8–100.4／498.8–506.6 |
| 热同选择、无基线，完整准备 | 387.9–398.9 |
| 热 manager、新选择修订，完整准备 | 431.9–432.9 |
| 热同选择、已发布基线，单块 | 0.378–0.477 |
| 真实 G1 父子管道，冷首块／末块 | 101.1–110.2／772.5–790.1 |
| 同管道，热无基线，末块 | 648.5–660.3 |
| 同管道，热已发布基线，单块 | 0.914–0.919 |

SDK 行仅量纯读源和上下文，Pi TUI 的初始化／渲染未执行。表中 Pion 管道数据均归更新前的实现。G1 行为真实两个 Node 进程、原 codec／pipe、只处理该 fixture 的注入服务；生产组合、Rust guardian、窗口 pump、GPUI 与 GPU 未进入实测。

### 旧加载路径的额外工作

1. **全分支首屏门。** Node 对全部分支构建祖先、轮次、工具／图片关联和指纹，再逐块显示投影。Rust 收齐才建最终工具组、索引、render key 与 live 合并。Pi 的压缩感知首屏路径省去了大量旧正文的 UI 准备。
2. **逐块 UI 往返与固定轮询。** 单块至多 200 个物理条目，触预算再缩块；样本实际 120 个 100 条 RPC，有 119 次大块试装回退。`advance_history_load()` 采用一个 worker 结果后立即返回，下一轮才续发。25 ms owner pump 每周期仅有 4 次提前唤醒。即使其余工作耗时为零，120 块仍至少 239 个 pass，对应约 1.15 s 调度下界；worker 无法赶上收包轮次时为 359 个 pass、约 1.75 s。这是源码时序下界，与管道数据有重叠。
3. **重复投影。** 冷管道插桩：Reader 239 次显示投影合计约 363–366 ms，120 次大小 stringify 约 10 ms；pipe 又做 120 次投影／stringify／Buffer，约 172 ms，其中投影约 162 ms。相同块在两层重复处理。
4. **额外取源和 runtime 初始化。** 稳定同戳下，Resume 与历史通常共享 sidecar manager，但仍有两次取源、缓存 lookup 和分支／模式扫描；冷 runtime 在独立进程再 SDK open。Resume 有多次 State 采样。首次接纳 runtime producer 还会直接标记历史待刷新，未先比较内容；可能追加一次零后缀读取、真实后缀或整分支重传，用户原事故具体档位待现场取证。
5. **共享文本额度造成普通正文裁减。** 旧完整页每帧共享 96 KiB 显示文本预算；该样本虽有全部 12,000 个条目槽，wire 上仅 5,760 条保留完整 2,048 字符。整分支覆盖与逐字正文保真需要分开验收。当前实现已按实际编码字节装页，完整页退出跨行共享文本裁减。

主要来源：`native/gpui/src/backend_chat.rs:1069`、`glass_window.rs:3074`、`backend_workspace/history.rs:130`；`src/host/native/conversation/history-reader.ts:311,395`、`history-transfer.ts:70`、`src/host/agent-pipe.ts:173`；`src/main/agent/agent-bridge.ts:5417,6368,8407`、`runtime-host.ts:74`。行号归本次源码快照。

## 后续授权与实施

用户已授权实施 #33：Pi 当前上下文先显示，完整历史和索引后台补齐。当前源码已接 [Context 首显与完整分支续传](gpui-pi-context-first-history.md)，保原 owner、真实终块 write 回执、隐私过滤及正文身份。上表约 43 ms 是 SDK 取源与上下文，约 780 ms 是旧 G1 完整传输；真实 Pi 交互、GPUI 点击到绘制／呈现、用户会话及原事故仍待取证，真实资料和业务窗口保持未操作。
