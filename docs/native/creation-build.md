# Oneiron 创作选装

桌面工作流的 Windows 安装包首次默认基础版，可勾选「创作工作台」。macOS 和 Linux 的 `creation`、`full` 含创作工作台，`lite`、`agent` 省去创作；`agent`、`full` 内置完整智能体依赖。详见[装配步骤](../../scripts/desktop-package/README.md)。

源码构建默认含[创作工作台](creation.md)。**基础版（Lite）保留「设置 → 创作」的安装说明和 Node 设置路由，裁掉创作编辑器、工程服务、媒体处理和工具工厂。** 两版共用版本号、`pion` 命令、用户配置和 Pi 根。选装参数最多指定一次。

在仓库根目录操作。沿用[本机安装](../development.md#本机安装linux-wayland)的 Node ≥ 22.19、本地项目依赖（含 Vite 和已打补丁的 Pi SDK）及 Rust 离线缓存。构建与安装脚本均无自动补依赖步骤。

## 只构建，不安装或启动

```bash
# 完整构建：按需选一条，生成 GPUI release 和六个 Node 入口
npm run build -- --without-creation
npm run build -- --with-creation

# 仅构建对应版本的 Node 后端，跳过 Cargo
node scripts/build-native.mjs --node-only --without-creation
node scripts/build-native.mjs --node-only --with-creation
```

`npm run build` 默认含创作。两版共用目标路径：GPUI 默认生成 `native/gpui/target/release/pion-native-dev`（自定义时以构建日志为准），Node 入口和 `pion-chunk-*.mjs` 写到 `out/main/`。`--node-only` 只更新 Node。旧哈希块留给原进程；核对裁剪时，从本次六个入口沿静态和动态导入检查工程、媒体实现，避免混入旧块或仅凭工具名判断。

## 本地选装、更换与移除

先退出 Oneiron，按需要执行其中一条：

```bash
npm run install:local -- --with-creation     # 安装创作，或从基础版换回含创作版
npm run install:local -- --without-creation  # 安装基础版，或移除创作组件
```

[安装脚本](../../scripts/install-local.mjs)先校验 SDK 补丁，独立构建到本次暂存区，使用 `bin/pion-native-dev`、`node/bin/node` 和 `service/` 下的六个 Node 入口、共享块及生产依赖。安装目录为 `$XDG_DATA_HOME/pion/versions/<版本>`，默认在 `~/.local/share/` 下，版本取 `package.json`。重新安装替换当前程序，无备份；配置、工程、素材、授权和已保存任务保留。

菜单和 `~/.local/bin/pion` 共用[已装程序](../../scripts/launch-local.mjs)，启动无需 Vite 或 Cargo。`~/.local/bin/pion --version` 只显示产品和版本号；在「设置 → 创作」区分未安装、已关闭和已开启。选装参数只在构建、安装或开发启动时使用。

## 开发与构建选择

以下命令会打开业务窗口，按需选一条：

```bash
./dev.sh                                          # 默认含创作
PION_NATIVE_DEV_CREATION=0 ./dev.sh                # 基础版，也适用于 npm run dev 和 npm start
node scripts/dev-native.mjs --without-creation     # 直接指定基础版
node scripts/dev-native.mjs --with-creation        # 直接指定含创作版
```

- `./dev.sh`、`npm run dev` 和 `npm start` 用环境变量选择版本。`PION_NATIVE_DEV_CREATION=0` 只影响开发构建。命令行选装参数请直接传给 `scripts/dev-native.mjs`，优先于环境变量。
- [共用构建脚本](../../scripts/native-dev-runtime.mjs)默认启用 Cargo feature `creation`，Lite 传 `--no-default-features`；Vite 将 `__PION_CREATION__` 替换为对应布尔值。开发构建只用 `agent-sidecar`、`agent-runtime`、`policy-client` 三入口，缓存键区分两版。生产另含 `profile-sidecar`、`diagnostic-sidecar` 和 `data-migration`。
- 开发和安装的 `--binary /绝对路径/pion-native-dev` 原样复用二进制，脚本未检测其编译选项。使用 Lite 二进制时同时选 Lite 后端。显式提供业务入口时也需自行配对。

## Node 依赖与裁剪范围

- 交互入口两版均接入[创作设置与路由](../../src/host/native/business/creation.ts)。基础版 `settings` 返回 `installed:false`、`enabled:false`，跳过已有创作偏好文件；开关、工程和预览请求提示安装。基础版 Node 入口无通往 `CreationWorkspace`、创作媒体模块或工具工厂的动态导入，视频壁纸和普通会话附件照常独立使用。
- 内置工具沿 [ONEIRON_TOOLS](../../src/shared/capabilities.ts) 使用 `oneiron_*` 名称。两版都保留 `oneiron_creation` 标识，`pion_creation` 仅供历史与旧设置兼容。含创作版的[会话运行时](../../src/main/agent/runtime-host.ts)在允许扩展且模块开启时才动态加载[工具工厂](../../src/main/agent/creation-tool.ts)。注册工具和读取设置均跳过工程加载；首次工程操作才加载 [CreationWorkspace](../../src/main/creation/workspace.ts)，导入、预览、导出等操作再按需加载媒体实现。
- 工具工厂静态引用 Pi SDK 和 `typebox`，Codex 适配器引用 SDK 的 `ModelRuntime`。Vite 保留 Node 内置模块及 `@earendil-works/pi-coding-agent`、`@earendil-works/pi-ai`、`typebox`、`node-pty` 的外部引用；两版其他功能仍需共享依赖。诊断、配置和 `policy-client` 的依赖图只允许 Node 内置模块及本地块。
- 两版安装都按 `package-lock.json` 复制本机生产包及嵌套依赖，跳过缺失的可选包。[智能体](../bots.md)打开数据库时才用 `createRequire` 解析 `pg`，本机安装时优先从当前工作树复制；缺少的 `pg` 及其生产依赖可从已选智能体资源根的 `node_modules` 取同一锁定版本。两版都随安装复制已准备的 PostgreSQL 和 Hindsight dev4。

**安装前核对依赖。** 生产依赖须按锁文件备齐，`@types/pg` 用于类型检查。此前[两版隔离安装与开关](creation-verification.md#两版隔离安装与开关)的验证使用临时副本。

## 媒体与服务

Windows 和 macOS 的打包入口见[桌面装配](../../scripts/desktop-package/README.md)。下表默认路径对应 Linux；Windows 从 PATH 选择 `.exe`，macOS 另查 `/opt/homebrew/bin` 和 `/usr/local/bin`。创作按操作调用本机程序。路径可在启动前用下列环境变量指定为绝对路径，与视频壁纸的 `--ffmpeg`、`--ffprobe` 分开。

| 默认程序 | 路径变量 | 用途与缺失时的表现 |
| --- | --- | --- |
| `/usr/bin/ffprobe` | `PION_CREATION_FFPROBE` | 探测媒体流和监看文件。程序缺失时，导入可按已知扩展名分类，缺少时长、尺寸等信息，影响 LUT 识别和录音核对。 |
| `/usr/bin/ffmpeg` | `PION_CREATION_FFMPEG` | 缩略图、波形、悬停预览、取帧、画面分析、代理、录音、混音、分镜预演、监看与导出。导入可缺省缩略图与波形，显式处理失败时报告错误。 |
| `/usr/bin/ffplay` | `PION_CREATION_FFPLAY` | 仅在监看播放有音轨且未静音时启动。启动失败或异常退出时提示并静音，画面继续。 |

- [监看与导出](../../src/main/creation/render.ts)：直接播放分别输出 RGBA 画面和 PCM 混音，预渲染使用 H.264/AAC MP4。监看需 `colorspace`、`showinfo`。导出默认 `libx264`，另可选 `libx265`、`mpeg4`、`prores_ks`，需本机编码器与目标容器兼容。字幕烧录用 `drawtext` 和本机字体 `Noto Sans CJK SC`，[Hald LUT](creation-exchange.md) 用 `haldclut`。
- [素材代理](../../src/main/creation/proxies.ts)：普通视频使用 H.264 MP4，透明视频使用 MOV 中的 RGBA PNG，各声流使用 AAC。带 Alpha 标记的 VP8/VP9 WebM 原件需对应的 `libvpx` 或 `libvpx-vp9` 解码器。旧工程缺解码提示时重新导入或重连，旧代理清除后重建。
- [本机录音](../../src/main/creation/recording.ts)：仅在窗口点「开始录音」后调用 FFmpeg。Linux 取 `pulse` 默认输入，Windows 通过 WinRT 选择默认麦克风交给 DirectShow，macOS 使用 AVFoundation。需对应输入支持和麦克风访问权限。按视频采样率录制 PCM 16 位 WAV，到时自动停止，核对波形和时长后加入新音轨。
- [生成服务](creation-providers.md)：即梦按 `PATH`、`~/.local/bin` 查找 `jimeng-novel`，EvoLink 从启动环境读取 `EVOLINK_API_KEY`，Codex 使用 SDK OAuth。安装程序无登录、上传或消费步骤。

本机安装未捆绑 FFmpeg 工具链、即梦 CLI 或上述字幕字体。Oneiron 的 MIT 许可只覆盖相应项目代码。另行分发时按实际 FFmpeg 构建选项及链接库核对 LGPL/GPL、编解码专利、字体与素材权利；Node、Rust、SDK 和其他依赖仍需[随包许可审查](licenses/gpui-license-closure.md)。

## 暂停与退出

含创作版首次默认开启。只想暂停时，先保存编辑，再点「设置 → 创作 → 关闭创作」。窗口与工具共用操作队列，关闭排在此前操作之后。保存成功即释放工程实例，界面隐藏创作入口、停止监看并清空临时表单。再次开启后，下一次工程操作创建新实例。重装含创作版沿用 `userData/creation/settings.json`。

开关变更沿现有能力刷新更新工具目录。已有会话等当前运行收尾后再更新工具列表；即使旧列表仍显示创作，[权限通道](../../src/host/policy-pipe.ts)和服务也会核对开关，排在关闭之后的请求按关闭状态处理。开启后仍受计划模式、工具偏好和工程授权约束。

正常退出时，Node 停止接收新操作并等待在途队列；GPUI 通知[监看任务](../../native/gpui/src/creation/video/playback.rs)停止并等待其收尾。关闭创作或退出应用均无远端撤单、退款或自动重发。结果未明时先核对原任务与账号记录。

[选装样例](../../tests/native/creation-install.test.mjs)在临时目录复用 Vite、设置域、工具标识和工厂，工程与媒体服务、SDK 入口及 GPUI 使用替身。样例覆盖参数、开发缓存、简化依赖图的裁剪与延迟加载、关闭后已注册工具的调用和重新开启。两版实际构建与未验证范围见[离线验收](creation-verification.md)。
