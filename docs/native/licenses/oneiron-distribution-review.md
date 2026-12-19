# Oneiron · 依赖与分发核对

范围：工作树中的锁文件、启动和安装脚本、Linux x64 本机安装 0.2.5，以及本次 README 用图。只读检查，未调用生成服务。以下是工程排查，正式分发前仍需按目标程序和适用协议复核。

## 即梦：外部命令与服务权限

[适配器](../../../src/main/creation/providers/jimeng.ts) 在 `PATH`、`~/.local/bin` 依次寻找可执行的 `jimeng-novel`，通过 `CommandRunner` 启动子进程，读取 JSON 回执。生成和查询使用 `--no-canvas`。缺少命令时提示用户检查路径。这个参数控制画布行为；模型目录、生成、查进度和取回结果仍可能联网，生成可能上传参考原件并扣费。

核对了 Git 跟踪文件、npm 清单和锁文件、[本机安装脚本](../../../scripts/install-local.mjs)和已装目录。未发现随附或自动安装即梦 CLI 的步骤或文件。本机的 `~/.local/bin/jimeng-novel` 是外部启动器，指向独立的 `~/.local/share/jimeng-novel/releases/`。这降低了复制、再发行 CLI 代码的风险。打包时继续排除其二进制、Skill、模板、说明书、商标图形和账户文件。

[官方 CLI 指南](https://jimeng.jianying.com/tutorials/drama-cli)介绍 Agent 工作流。[用户服务协议](https://lf9-cdn-tos.draftstatic.com/obj/ies-hotsoon-draft/vco/17620dba-f821-4a18-85f9-b8b11f73304a.html)将 CLI 纳入服务范围。第 2.2 条限定中国大陆与官方渠道，第 2.5 条限制复制、改编、仿制、转售和镜像提供服务，第 5.1 条对官方工具授权范围内的自动化设有例外，第 9.8 条限制品牌标识展示。兼容性声明仅说明独立关系，品牌使用仍需核准。[付费服务协议](https://lf3-cdn-tos.draftstatic.com/obj/ies-hotsoon-draft/dreamina/b966ce40-d931-4397-8def-38fe5d03c729.html)另有账号与团队权益限制。本次核对了用户服务协议原文及付费协议公开片段，未取得针对 Oneiron 的书面授权。面向公众推广或收费前，应核对用户当时接受的 CLI 专项条款、第三方界面调用、自动查询频率、地域、素材授权与生成物用途。只作兼容性描述，避免暗示官方合作；托管代跑、转售积分、共享账户需单独评估。Codex 与 EvoLink 也各有服务和输出条款。

## 逐层检查

| 范围 | 已见证据 | 公开分发前的工作 |
| --- | --- | --- |
| Oneiron | [MIT](../../../LICENSE)，原署名为 Pion contributors | 保留版权行和许可全文，第三方代码按其各自条款处理。 |
| Node 与 Pi | [锁文件](../../../package-lock.json)去掉根与 `dev` 项，137 项：MIT 73、Apache-2.0 38、BSD-3-Clause 13、ISC 9、BlueOak-1.0.0 3、0BSD 1。已装目录中匹配 136 个路径，版本均相符，Node 自带 `node/LICENSE`。 | [当前清单](../../../native/licenses/node-current.md)补录了[旧表](../../../native/licenses/node-selection.json)缺失的 64 个路径与版本组合。已收录 Pi 1.10.0 上游根许可、MCP 与 TypeBox 通知及三份 README 内嵌条款。三个 AWS 包与 `proxy-agent-negotiate` 的归属通知待核，另核 `node-pty` 预编译组件。 |
| Rust 与本地补丁 | [GPUI 锁文件](../../../native/gpui/Cargo.lock) 676 项，`gpui-pre-apple` 含同版本本地和注册表两个来源。按名称和版本比对[旧表](../../../native/licenses/rust-selection.json)，新增的三项为工作区库 `oneiron-files`、`pion-ui`、`pion-raytrace-lab`。本地 GPUI Linux、Windows、macOS、Apple 和 WGPU 补丁为 Apache-2.0，Naga 为 MIT OR Apache-2.0。 | [当前 Rust 表](../../../native/licenses/rust-current.md)逐项匹配 666 个外部条目的名称、版本、归档校验值，另列十个本地清单。KDE blur XML 和生成绑定的 LGPL-2.1-or-later 范围仍是 Linux 候选阻断项。核对本地补丁与上游差异、Apache 修改声明和 NOTICE、Unicode 数据许可、BSD 等署名；多许可的 AND 分支需同时满足。 |
| 文件级源码义务 | `option-ext`、`cbindgen`、`dwrote` 标为 MPL-2.0；`self_cell` 有 Apache-2.0 选项，`r-efi` 有 MIT 选项。 | 区分构建工具、目标平台和实际分发代码。对随包 MPL 文件提供对应源码、修改及获取方式，见[源码准备记录](../../../native/licenses/SOURCE-OFFER.md)。检查 libfuzzer、Apple SDK 派生范围等[已有待审项](gpui-license-closure.md)。 |
| 智能体运行包 | [安装脚本](../../../scripts/install-local.mjs)可复制 PostgreSQL、pgvector 与 Hindsight 运行包。本机可见 PostgreSQL、pgvector 的许可、Hindsight MIT、Python 通知和补充源码。 | Hindsight 的 `licenses/dependency-notices.json` 中 71 个 wheel 的 `licenseConcluded` 均为 `NOASSERTION`，表示该字段未下结论。[wheel 元数据清单](../../../native/licenses/memory-current.md)单列发行包声明；需联查 `supplemental/LICENSE-REVIEW.json`、原生库和对应源码。核心项目的 MIT 仅覆盖相应代码。 |
| 字体、截图、媒体 | [Noto Color Emoji](../../../native/gpui/fonts/OFL.txt) 为 OFL-1.1。本次四张截图来自隔离的真实 GPUI 窗口，背景沿[像素场景源码](../../../native/raytrace/src/landscape/)，对话为手写虚构示例。 | 字体再发行附版权及 OFL 原文；系统字体仅在本机渲染。保留界面素材来源记录，旧图片另行核权。系统 FFmpeg、编解码器、用户导入的影音及人物肖像分别核权。 |

## 0.2.8 三平台构建前复核

- `package-lock.json`、`native/gpui/Cargo.lock` 的 SHA-256 与当前清单一致。Linux 本机安装中的两份清单、第三方声明、字体许可与源码树一致。`native/licenses/sources/` 的 dwrote 0.11.5 和 option-ext 0.2.0 源码包与锁文件校验值相符。仍需对照每个产物的目标依赖、源码获取说明和本地修改，区分 cbindgen 等构建工具。
- Node 清单仍标有四处待核：`@aws-sdk/credential-provider-http`、`@aws-sdk/credential-provider-login`、`@aws-sdk/nested-clients` 和 `proxy-agent-negotiate`。本机 Hindsight 运行包仍有 71 项 `licenseConcluded: NOASSERTION`。仅在装入对应资源时核对该目标的原生库、wheel 与补充源码。
- Linux 的 `gpui-linux/src/linux/wayland/{client,window}.rs` 实际引用 KDE blur 绑定，需审查 XML 和生成代码的 LGPL 范围。Windows 核对 ConPTY、OpenConsole、DLL 和字体依赖；macOS 分 ARM64 与 Intel 核对 SDK 派生文件、链接库和 PTY 辅助程序。
- [手动构建](../../../.github/workflows/desktop-installers.yml)只上传 CI 产物。待各目标解包复核、安装与卸载、GPU、输入法、终端、数据恢复、性能和 G4–G7 验收。macOS 编译未要求 Apple 账号；Developer ID 签名、公证及正式发布另行处理。

## 0.2.11 正式发行复核

- [安装包构建](https://github.com/NiST0001/Oneiron/actions/runs/50502313559)对应 `abd880ff`。以下新增材料需随新构建交付，原草稿的安装包保持原内容。
- Node：锁定的三个 AWS 包与 [v3.1188.0 的 packages-internal](https://github.com/aws/aws-sdk-js-v3/tree/1142402824e09af52408273fe3c9bd1d90f5ab24/packages-internal) 版本逐一相符，根 LICENSE 与 T03 正文一致。`nested-clients` 的 npm 目录字段沿用旧路径。按 [npm 来源记录](https://registry.npmjs.org/-/npm/v1/attestations/proxy-agent-negotiate@1.1.0) 定位的上游提交在根及 negotiate 目录均缺独立版权行，T63 明列作者和 MIT 标准条款。是否需维护者补充声明仍待确认。
- Linux：`wayland-protocols-plasma` 0.3.12 的 crate 与 Cargo.lock 校验值相符，COPYING.LIB 与随附文本逐字节一致。已补入 [当时的 blur.xml 原文](https://github.com/NiST0001/Oneiron/blob/7e1fa711f818daabd22dd079e2ba6025e42958a4/native/licenses/assets/wayland-plasma-blur.xml)。GPUI 的 Wayland client 和 window 实际使用生成的绑定。LGPL 对生成代码的范围及相应源码、重链接义务仍待审查。
- [四目标运行包](https://github.com/NiST0001/Oneiron/actions/runs/50500135983)：下载归档 SHA-256 与 Actions 一致，逐份核对 PostgreSQL、pgvector、CPython、Hindsight 和 Oneiron 许可路径。四份安装记录的 71 项名称和版本与 [清单](../../../native/licenses/memory-current.md) 一致。69 项带独立许可或通知路径，另两项补入对应上游文本。已下载并校验三个 [MPL 源码归档](../../../native/licenses/SOURCE-OFFER.md#python-packages)。仍需核对各目标内嵌原生库、源码对应性及最终安装内容；有文件只证明材料存在。
- 后续构建移除 Plasma 依赖、KWin 模糊分支和随包的 blur.xml。文件窗口仅使用 Wayland `ext-background-effect-v1`。旧版许可取证继续保留。桌面发行改用自动化构建、启动检查、许可与附件核对，人工实机验证仅作可选记录。

## 发布前优先级

1. 分别列出源码包、基础版和完整版实际交付文件，包括嵌套依赖、动态库与运行包。按交付版本刷新清单，核对许可证、版权、NOTICE、修改声明和需要交付的源码。
2. 用最终包核对[既有发行检查](gpui-license-artifact-audit.md)，特别检查旧图片、字体和当前引入的运行组件。仅有仓库内的说明文件仍缺收件人实际收到材料的证据。
3. 对第三方服务保留适用协议版本、账号授权和素材授权记录。商业集成范围不明确时，先向服务方取得书面确认。
