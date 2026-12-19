<div align="center">

<img src="native/gpui/icons/lily.png" width="76" alt="Oneiron 像素百合">

# Oneiron

**在同一个窗口里写代码、与智能体协作、剪辑短片。**

基于 [Pi Coding Agent](https://www.npmjs.com/package/@earendil-works/pi-coding-agent) 的原生桌面工作区 · Linux / Wayland · Rust / GPUI · [MIT](LICENSE)

[快速开始](#快速开始) · [项目与对话](#项目与对话) · [长期智能体](#长期智能体) · [创作工作台](#创作工作台) · [外观](#外观) · [文档](#文档)

<img src="docs/images/oneiron/harbor.webp" width="100%" alt="Oneiron 首页：废墟圣环背景与最近会话">

</div>

## 快速开始

Linux 桌面使用 **Wayland**。[Windows（Vulkan）和 macOS（Metal）](docs/development.md#桌面平台支持矩阵)已接入开发源码，安装及实机验证仍在进行。

**首次使用**：从应用菜单打开 **Oneiron**，或在终端运行 `oneiron`。在设置中选择模型，添加项目文件夹，确认信任该项目后新建会话。可以先用「计划」讨论方案，再切到「构建」修改代码。

**选择安装包**：Windows 安装时分别勾选「创作工作台」和「智能体运行环境」。macOS 和 Linux 按需下载一个版本：

| 版本 | 创作工作台 | 长期智能体及完整依赖 |
| --- | --- | --- |
| Lite 基础版 | — | — |
| Creation 创作版 | ✓ | — |
| Agent 智能体版 | — | ✓ |
| Full 完整版 | ✓ | ✓ |

各版均支持普通项目对话。Agent 和 Full 内置数据库和记忆服务，无需另装 Python。可选版本以对应平台提供的安装包为准。

**从源码运行**：先安装 Node.js 22.19 或更高版本（推荐 24）和 Rust 工具链，按[开发说明](docs/development.md)提前下载离线构建所需的 Rust 依赖。然后在仓库根目录运行：

```bash
npm ci     # 安装 Node 依赖并应用 Pi SDK 补丁
./dev.sh   # 构建并启动开发版
```

| 构建与安装                             | 命令                                          |
| -------------------------------------- | --------------------------------------------- |
| 仅构建                                 | `npm run build`                               |
| 为当前用户安装 Oneiron，包含创作工作台 | `npm run install:local`                       |
| 安装基础版，不含创作工作台             | `npm run install:local -- --without-creation` |

> 从源码安装时，创作开关与智能体依赖分开选择。使用长期智能体前请按[运行条件](docs/bots.md#运行条件)准备数据库和记忆服务，本机安装脚本会一并复制。

<details>
<summary><strong>从旧版迁移配置与备份数据</strong></summary>

Oneiron 默认将项目列表、设置和草稿保存在 `~/.config/oneiron`。如果 `XDG_CONFIG_HOME` 指向绝对路径，则使用 `$XDG_CONFIG_HOME/oneiron`。

点击「设置 → 通用 → 迁移旧配置」并确认，关闭所有 Oneiron 窗口后重新启动。程序会先将当前配置备份到同级的 `oneiron.backup-*`，再完整复制旧 `pion` 目录，**替换当前配置**。旧目录保留，两份配置不会合并。用 `PION_USER_DATA_DIR` 自定义配置目录时，程序会跳过迁移。

Pi 会话与认证默认保存在 `~/.pi/agent`，可用 `PI_CODING_AGENT_DIR` 指定。备份时请另存此目录、外部智能体目录和创作工程。

</details>

## 项目与对话

按项目、Git 工作树和文件夹整理会话。长按顶栏页签 **0.4 秒**，拖到边缘即可分栏，让对话、代码审查和终端并排显示。

![对话中的 TypeScript 代码块与复制按钮](docs/images/oneiron/beacon.webp)

![写作对话中的简短回复](docs/images/oneiron/night.webp)

- **回看对话**：用左侧跳转条定位到某轮，输入 `/keyword 关键词` 搜索正文，也可从一条消息分叉，尝试另一种方案。
- **跟进任务**：在输入框上方查看思考、工具和消息队列；在「任务」页管理步骤、依赖和进度。临时分工可开启子代理，默认关闭。
- **核对改动**：对话内回看当轮修改，「审查」查看当前工作树的差异与冲突，「提交树」追溯提交历史。
- **查看用量**：「统计」显示当前会话的上下文、Token 和运行时间；「使用总览」按日期、项目和模型汇总用量与估算费用。

<details>
<summary><strong>常用快捷键</strong></summary>

| 位置       | 按键                                       | 操作                               |
| ---------- | ------------------------------------------ | ---------------------------------- |
| 输入框     | `Enter` / `Shift+Enter` / `Tab`            | 发送或引导当前回复 / 换行 / 排队   |
| 输入框     | `↑` `↓` / `@` / `/`                        | 回顾用户消息 / 引用附件 / 查看命令 |
| 正文搜索   | `n` / `Shift+N` / `Esc`                    | 下一处 / 上一处 / 退出             |
| 文件选择器 | `Ctrl+1` 至 `Ctrl+4`                       | 列表、网格、分栏、详情             |
| 文件选择器 | `Ctrl+L` / `Ctrl+F` / `Ctrl+D`             | 输入路径 / 搜索 / 收藏目录         |
| 文件选择器 | `空格` / `F3`                              | 快速预览 / 放大图片                |
| 终端       | `Ctrl+C` / `Ctrl+Shift+C` / `Ctrl+Shift+V` | 中断 / 复制选区 / 粘贴文本         |

[文件选择器](native/files/README.md)中的改名、移动和删除即时生效，取消选择只会关闭窗口。项目或分支改名请从侧栏右键进入，以保留会话关联。

</details>

## 长期智能体

> [!WARNING]
> **长期智能体是实验性功能，建议先用非关键任务试用。**
>
> **心智模式通常比普通模式消耗更多 Token，按量计费时费用可能显著增加。**

每个智能体都有独立的会话、数据目录和本地数据库。右键顶栏「智能体」可展开「记忆」与「状态」。

- **普通模式**：用提取模型整理对话中的事实，用嵌入模型查找相关记忆。
- **心智模式**：可为理解、决策和行动分别选择模型与思考等级，直接用 pgvector 检索记忆。

心智模式需要 PostgreSQL 和 pgvector。普通模式还需要自带 Python 的 Hindsight 记忆服务。完整运行包包含两种模式的依赖。模型需自行选择，可使用本地或云端服务。

## 创作工作台

> [!WARNING]
> **创作工作台是实验性功能。** 建议先用素材副本试用，定期备份工程和原始素材。

在独立工程中管理素材、角色和场景，对照图片版本，用节点串联生成结果，再到多轨时间线剪辑、调色、混音和添加字幕。

**剪辑与导出**：请先[安装 FFmpeg](docs/native/creation-build.md#媒体与服务)，确保系统中有 `ffmpeg` 和 `ffprobe` 两个命令。Oneiron 用它们读取媒体信息、生成预览和导出视频。已安装的用户可以直接用三张图片，跟着[教程](docs/native/creation-quickstart.md)剪出一部 15 秒短片，无需开通 AI 生成服务。

**AI 生成（可选）**：即梦和 EvoLink 支持生成图片和视频，Codex 支持生成图片。使用即梦前，请单独安装[官方命令行工具 `jimeng-novel`](https://jimeng.jianying.com/tutorials/drama-cli)，登录自己的账号并查阅[服务协议](https://lf9-cdn-tos.draftstatic.com/obj/ies-hotsoon-draft/vco/17620dba-f821-4a18-85f9-b8b11f73304a.html)。Oneiron 是独立项目，未捆绑该工具。

## 外观

![设置中的外观页：五种内置背景和本机 SVG 入口](docs/images/oneiron/appearance.webp)

在「设置 → 外观」切换五种动态背景或加载本机 SVG，调整开场动画、字体和输入框。按 `F12` 可调玻璃的磨砂、透射、反光和消息光条。

## 权限与费用

- 终端以当前系统用户身份运行，切换页签后进程继续运行。执行前请核对项目路径、工具权限和命令内容。
- 云端服务可能接收提示词、上下文和参考文件。未命名的新会话首轮正常结束后，会额外请求一次模型生成标题。图像页点击「生成」可能立即扣费，视频剪辑台可先预览请求。

## 文档

[文档索引](docs/README.md) · [功能说明](docs/feature-contracts.md) · [创作手册](docs/native/creation.md) · [开发与构建](docs/development.md) · [原生架构](native/README.md) · [贡献约定](AGENTS.md)

Oneiron 自有代码采用 [MIT](LICENSE)，内置 Noto Color Emoji 采用 [OFL-1.1](native/gpui/fonts/OFL.txt)。依赖清单与许可见[第三方声明](native/licenses/THIRD_PARTY_NOTICES.md)，正式发行前的待核事项见[分发核对记录](docs/native/licenses/oneiron-distribution-review.md)。
