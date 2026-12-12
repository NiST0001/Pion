# 本机可选：Cua Driver MCP

Pion 的自研 ComputerUse 已退役。可选的本机 Cua Driver MCP 只返回当前连接可见的完整会话计数。当前 Pion 无法通过此接入看屏幕、查看截图、点击或按键。旧安装与已有 `out` 仍是原构建，接入改动仅在新构建中生效。

上游 0.70.7 的 [action support](https://github.com/trycua/cua/blob/55bb754db86b3b16e0dce707e51985d93461a42d/libs/cua-driver/docs/action-support.md) 列明：niri 浮窗支持选窗截图和按窗口坐标点击，平铺窗口两项均不支持。

## 配置、使用与停用

1. **安装驱动。** 在 [Cua 官方发布页](https://github.com/trycua/cua/releases)查找 `cua-driver-rs-v0.70.7`，按上游说明自行安装适合本机的可信二进制。Pion 不内置、不下载、不自动安装驱动。
2. **合并用户配置。** 备份已有的 `agentDir/mcp.json`（通常是 `~/.pi/agent/mcp.json`），再合并[模板](../examples/mcp/cua-driver.json)的 `mcpServers.cua-driver`；文件不存在时可从模板新建。保留其他项，勿直接覆盖同名项。将 `command` 填为 `cua-driver` 的绝对路径；Windows 须带盘符且文件名为 `cua-driver.exe`（如 `"C:\\Tools\\cua-driver.exe"`）。保留 stdio、固定参数 `mcp --direct --text-only --no-overlay` 及模板默认的 `enabled: false`、`exposure: "hidden"`。无需项目配置；不使用项目覆盖、shell 包装或远程服务器。
3. **显式开启。** 在「设置 → 工具与能力 → MCP」单独开启 `cua-driver`，或将用户配置中该项设为 `"enabled": true`。已有单项设置优先；标准预设不会隐式开启。直接改文件后，若已有后端，等本轮收口再正常退出并重开 Pion，让后端读取新配置。显式开启后，后端启动可建立 stdio 并发现工具；预热、查看或刷新状态均不会调用计数工具或打开驱动 GUI。
4. **查询计数。** 在「技能与工具 → MCP」核对所选会话后端的连接状态；设置页的“已应用”只表示开关已应用。连接且工具可用后，可发送「请调用 `mcp__cua_driver__list_sessions`，只告诉我当前连接可见的会话数」。这是普通模型轮次，沿用普通 SDK 工具权限。Pion 仅以 `direct` 注册经过校验的真实工具，只返回本连接的完整计数；分页或结果不符时返回错误。连接失败时先关闭该项，再核对版本、路径和参数，并检查原生 MCP 是否被旧插件接管。
5. **停用。** 在「设置 → 工具与能力 → MCP」关闭 `cua-driver`。若文件设过 `"enabled": true`，也将其改回 `false`；只改文件时须确认没有单项开启覆盖，并按第 3 步重新加载配置。设置待应用时，等所属轮次和在途 RPC 实际结束。取消或超时的 MCP 请求仍占用调用槽，直到收到对应响应或原连接实际关闭。停用沿用 Pi 1.10.0 原生关闭语义：由 Pi transport 确认直接 child 退出及本机 stdio 句柄关闭；超时路径可能强制断管，后代进程是否存活、管道是否自然 EOF、远端操作是否物理停止均保持未知。原 pending、onClose、close 与 start 屏障继续保留；隐藏工具、关页面或停止等待均不足以确认 transport 收尾。transport 收尾未知时保持隔离，不自动重连；上述物理状态未知也不补造停止凭证或授予工具权限。

## 权限边界

- 上游 MCP 握手中的名称和版本只用于检查协议兼容性，无法证明二进制来源或进程的 OS 身份。外部进程以当前系统用户权限运行；stdio 和 Pion 工具权限均非 OS 沙箱。查看能力目录和状态只读，既不启动驱动，也不触发认证或模型调用。
- 本接入未获捕获、键鼠或截图外发许可，三者各需独立明确批准；安装、启用和连接均不授予这些许可。涉及的真实驱动/会话身份、目标、外发目的地及实际停止边界无法核对时即拒绝操作。换模型、换传输、计费回退及重新授权均不自动发生。
- 已知的 Codex 截图外发上限仍是原会话绑定的实际 `openai-codex / openai-codex-responses` 模型、官方 `https://chatgpt.com/backend-api/codex/responses` 与显式 SSE；这条上限不授予发送权限，也没有新版实传验收。MCP 不扩大外发范围。

## 旧数据与历史证据

旧协调目录 `<系统账户 home>/.pion-computer-use-coordination-v1/` 中已有的 marker、维护归档和完成记录，以及保存过截图的 SDK 会话文件，均原样保留。启用或停用 MCP 无需清理、迁移这些数据，也不恢复旧授权。旧桌面图片及带旧截图标记或来源未核实的历史只留本地。原有内建 Codex 生图仍走独立的 Images 请求和自己的授权，不携带旧截图会话历史。详见[功能约束](feature-contracts.md#本机-computer-use-mcp-与旧历史)。

历史记录：自研路线曾在本机 niri 中由用户选定窗口，取得一张带 heartbeat 的本地预览并完成显式 Stop；随后分别记录了主文档重载和来源关闭触发的撤权收尾。两轮旧 marker 的获准维护分别完成并保留各自归档。这些记录仅涵盖当时的自研实现，未执行键鼠或模型图片外发，也不作为 Cua Driver 的验收证据。
