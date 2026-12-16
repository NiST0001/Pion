# Oneiron

[pi coding agent](https://www.npmjs.com/package/@earendil-works/pi-coding-agent) 的原生桌面客户端。当前唯一桌面前端为 GPUI，开发目标为 Linux Wayland；候选包和正式发行仍阻断。

## 从源码运行

需要 Linux Wayland、Node ≥ 22.19（推荐 Node 24）、已准备的 Node 依赖及匹配的 Rust 工具链与离线缓存。详见[开发说明](docs/development.md)。

```bash
./dev.sh       # 构建并启动 GPUI 开发版；也可用 npm run dev 或 npm start
npm run build  # 构建 GPUI release 和 Node 服务，不启动窗口
npm run install:local  # 将当前版本安装为本机默认的 pion 和 Oneiron 菜单入口
```

默认启动仍需要 Node、Pi SDK 和业务 sidecar，沿用本机原有配置与 Pi agent 根。现有会话、设置、凭据和包配置留在原处，无需导入。内置工具使用 `oneiron_*` 名称（如 `oneiron_task`）。旧会话和工具开关可继续使用；数据路径、`PION_*` 环境变量和 `pion` 启动命令保持原样。`--branch` 直接调用所选工作树的 `scripts/dev-native.mjs`；缺原生入口即停止。

本机安装前请先退出 Oneiron。也可运行 `bash scripts/install-local.sh`。安装沿用 `package.json` 版本号，同版可重装；升级直接替换旧版，**不留程序备份**。运行 `~/.local/bin/pion --version` 查看版本。详见[本机安装](docs/development.md#本机安装linux-wayland)。

## 使用

- 在侧栏选择项目和会话；提供商与模型在「设置」配置。会话状态栏也可打开模型与思考等级选择器。
- 要保留会话关联，请在侧栏右键项目或分支，核对新路径后确认改名。项目改名移动真实目录，保留分支名；分支改名同时修改本地 Git 分支和工作树目录，主工作树的分支改名会移动项目根目录。远端保持原样。在文件管理器中改名，旧会话仍归原路径。
- 顶栏「创作」可建独立工程、整理实体和图片、剪辑多轨音视频。默认含创作，可在「设置 → 创作」关闭或[选装基础版](docs/native/creation-build.md)。跟着[三镜六帧示例](docs/native/creation-quickstart.md)用自己的图片做一部 15 秒短片，本地剪辑和导出无需生成服务。
- 顶栏「智能体」可创建普通或心智智能体，右键展开「记忆」。首次使用请先准备 [PostgreSQL 和记忆运行包](docs/bots.md#运行条件)。
- 新会话首轮正常结束后，Oneiron 会用当前模型额外请求一次，生成并保存标题，可能产生费用。手动命名优先；生成失败时保留首条消息预览。
- **Enter** 发送（运行中沿原引导语义），**Tab** 排队，**Shift+Enter** 换行。支持图片、文件和 `@` 引用；历史跳转条用于定位，回底按钮用于恢复跟随。
- 添加附件、项目目录和创作素材时，可切换**列表、网格、分栏、详情**（文件区按 **Ctrl+1/2/3/4**）。列表和网格双击进入文件夹，分栏单击文件夹向右展开，点左栏其他目录可切换分支。选中图片后点「预览」或按 **F3** 放大，**Esc** 返回。
- 文件选择器侧栏可选**图文、图标、文字**，仅图标时点 **»** 展开。点「收藏当前」或在文件区按 **Ctrl+D** 收藏当前目录，也可以右键文件夹选择「收藏文件夹」。每项可自定义分组、名称、颜色、图标，或显示完整路径。拖动收藏调整顺序，右键编辑或取消收藏。侧栏还可打开最近位置、目录树、回收站、常用目录和设备。
- 文件选择器中按 **Ctrl+L** 输入路径并实时预览。用 **↑↓** 切换候选，**Tab** 补全，**Enter** 进入目录或定位文件。编辑路径时按 **Esc** 恢复原列表，再按一次取消。**Ctrl+F** 搜索当前目录，**Ctrl+H** 切换隐藏项。点面包屑返回上级，点「筛选」开启子目录搜索，按扩展名、大小、修改日期筛选、排序和分组。Ctrl+滚轮缩放，Ctrl+0 复位。附件和素材可用 Ctrl 点选多项、Shift 连选或拖动空白处框选。
- 右键或点「管理」操作本机文件。**Ctrl+N / Ctrl+Shift+N** 新建文件 / 文件夹，**F2** 改名，**Ctrl+C/X/V** 复制、剪切、粘贴，**Ctrl+I** 看属性。内部拖到目录默认移动，按 Ctrl 复制。**Delete** 送到回收站，**Shift+Delete** 列出目标并确认后永久删除。**Ctrl+Z / Ctrl+Shift+Z** 撤销 / 重做可逆操作。**文件操作即时生效，取消选择只关闭选择器。**
- 选中后按**空格**快速预览，方向键换项，Esc 返回。图片、目录和文本可直接查看；PDF 可翻页，音视频可看波形或取帧，压缩包可浏览清单，OBJ/STL 可转动线框。可选系统工具及范围见[文件核心](native/files/README.md)。
- 输入 `/` 查看命令。普通子代理、任务历史和 `/verify` 保留；独立 `/agents` 工作流已退役，旧数据原地保留。
- 内置 [Noto Color Emoji](native/gpui/fonts/OFL.txt)（OFL-1.1）。在「设置 → 外观 → 页面字体 → Emoji 字体」填写字体名或本机文件绝对路径，留空应用恢复内置字体。
- 开场时点击或按 Esc 即可跳过。在「设置 → 外观 → 启动动画」分别选择聚拢、驻留、消散的方向和速度，点「组合预览」查看全程，再点「保存开场」。也可关闭「启动时播放」。
- 在「设置 → 外观 → 背景」点击预览卡片即可切换并保存。默认是黎明海面，另有[四款像素动态背景](native/raytrace/src/landscape/)和本机 SVG。首次使用 SVG 时，填写本机文件绝对路径并按回车。
- 「统计」显示本轮和已保留运行的累计用时。AI 消息左侧默认橙色光条，用户消息右侧默认淡蓝色。按 F12，在「调整对象」选择对应光条，在「渲染」中调色和亮度，亮度设为 0 可单独关闭。
- 切到「终端」即可输入命令。每个项目或工作树复用自己的 Shell。Linux 使用 Oneiron 的 Bash 提示符和代码字体，跳过系统与个人启动脚本，命令历史只留在本次 Shell。**Ctrl+C** 中断命令，拖选后按 **Ctrl+Shift+C** 复制，**Ctrl+Shift+V** 粘贴文本。切换页签保留进程。终端依赖与运行时 Node 匹配的 `node-pty`。
- 主题、场景、玻璃与渲染选项位于「设置 → 外观」，F12 可直达画面参数。

## 文档

- [GPUI 切换台账](docs/native/gpui-transition-ledger.md)：旧功能映射、有意退役与待验收项。
- [开发与构建](docs/development.md) · [源码导航](docs/development.md#当前目录入口) · [功能约束](docs/feature-contracts.md) · [开发约定](AGENTS.md)
- [文档索引](docs/README.md) · [原生文档与历史收据](docs/native/README.md)

切换前 Electron 界面留档：[深色](docs/images/screenshot-dark.png) · [浅色](docs/images/screenshot-light.png)。

[MIT License](LICENSE) · [原生第三方许可与通知](native/licenses/README.md)
