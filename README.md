# Pion

给 [pi coding agent](https://www.npmjs.com/package/@earendil-works/pi-coding-agent) 做的桌面客户端，主要是想做个自己觉得好看的外观。

<p align="center">
  <img src="docs/images/screenshot-dark.png" alt="Pion 深色界面" width="49%">
  <img src="docs/images/screenshot-light.png" alt="Pion 浅色界面" width="49%">
</p>

## 主要功能

- 流式对话、思考折叠、代码高亮，支持图片、文件和 `@` 引用。
- 多项目、嵌套会话文件夹与归档、Git worktree、差异审查和提交图。
- 任务计划、并行子代理（默认模型与思考等级自动保存）和多 Agent 工作流。
- 工具、MCP、Skill 和扩展开关，Token 与估算费用统计。
- Codex 生图与参考图编辑（实验功能，需登录和图片额度）。
- 内置终端、浏览器、多种主题，可自动保存的分栏布局。
- 系统通知显示所属项目、会话及完成摘要；权限提醒列出工具、类别和风险。

## 使用

打开后，在设置里配置模型，再选择项目。已有的 pi 用户配置可以继续使用。

- **Enter** 发送，运行中追加引导；**Tab** 排队；**Shift+Enter** 换行。
- 用户消息下方显示本地发送时间；每轮末尾显示完成时间与耗时，旧历史缺少完成记录时保持未知。
- 同一会话重新打开或切换回来时恢复上次阅读位置；输入框上方右下角的箭头可回到最新内容并继续跟随。
- 输入 `/` 查看命令。
- 分支标题的新建会话按钮旁可新建文件夹；手动排序下，同级文件夹与会话可混合拖排并自动保存。会话拖到文件夹标题上下边缘调整顺序，中央移入文件夹；拖到分支标题回到根级，右键菜单也可移动或归档。
- “技能与工具”下方的“归档”打开归档面板，可搜索、打开或恢复会话。

## GPUI 原生开发版

Linux Wayland 启动入口：`./dev.sh --branch` 选择 GPUI 工作树，或在当前 GPUI 工作树直接运行 `./dev.sh`（需已准备 Rust 1.98.1 与离线依赖）。默认窗口为只读工作区，后台保持诊断 sidecar；显式开发 fixture 保留草稿及样本页。正文/控件/固定 VT 原型及局部外观已完成本机 Wayland G2 定向验收，范围与临时字体前提见 [P2 记录](docs/gpui-p2-ui-shell.md)。Agent、认证、模型和真实 PTY 仍关闭。P1/G1 的独立 Node 业务闭环已完成隔离验收，GPUI 聊天和其他业务 UI 接线继续推进；详见 [G1 证据](docs/gpui-p1-profile-sidecar-evidence.md)。已有二进制启动和隔离缓存配置见 [原生开发说明](docs/development.md#gpui-原生开发版linux-wayland)。

P3 已加入内存合成会话、显式连接的只读元数据页/退出屏障及 Linux 历史快照分页/索引服务；离线构建、定向回归与隔离进程验证通过。未配置时工作区仅诊断握手；完整显式隔离路径存在时，本机只读服务随窗口首帧启动并自动加载历史，普通界面无连接步骤；自动加载、滚动分页与紧凑导航已通过本机定向复测，索引布局修复和本机会话阅读定向复测已通过，显式交互分支的隔离 faux 聊天、权限/提问、SDK 身份归并及跨重启阅读已有定向验证，见[业务纵切](docs/gpui-p3-conversation.md)；原生附件私有原图/顺序收据与精确身份队列操作已有离线及隔离 SDK/faux 进程证据，附件选图顺序及 Tab/队列取回已有本机定向 GUI 证据；PNG 私有预览、@ 文件引用、真实消息/轮次时间及基本未知/跨后台控制已完成冻结范围的 P3/G3 验收，含最新离线集成、实际 SDK/faux、GUI 与同根阅读恢复，见[签收记录](docs/gpui-p3-g3-acceptance.md)；JPEG 预览、图片双击编号引用及完整矩阵移交 P4/P7，见 [P3 首轮](docs/gpui-p3-chat-slice.md)与[只读管道](docs/gpui-p3-readonly-pipe.md)。

P4 进行中：八业务域及 Auth、草稿/图片、资源与 Markdown/渐显已接源码；Usage 完整分布分页/偏好/后台、冷态模型目录、原生命令导航与私有剪贴板提交、共享 fork 发布已补齐源码。当前统一离线、v15b 产物发布与限定 SDK/faux、Git、工作流、会话/ACK/CAS、模型目录/设置进程已有分层收据；fullDeps 继承原只读 seal，旧未知/失败保原范围。本机定向 busy FIFO 已验：能力变更等原轮次/abort RPC 收口后优先应用，再自动发送一项；子会话原工厂/实际父会话来源、列表/详情、错 parent/backend/旧 revision 拒绝及选择退休保批次已有独立 qualified 收据，原 user 事件观察断言失败保留，实例已正常收尾；TTL 过期与 GUI 父控件 inert 待验。活跃 checkpoint、steer 与外部完成监听器延迟未覆盖，系统剪贴板实际写入及完整 UI 仍待验，G4/#5 仍未完成。项目内 PNG/JPEG 选图、草稿落盘及修后正常关闭已有定向证据；A/B 与 JPEG 跨重启目视恢复、完整八页交互/混合拖排及其他固定矩阵仍待 G4 签收，用户暂缓重开 GUI。JPEG 保严格有界子集，原认证、真实模型/收费和新业务副作用继续独立准入。失败历史及最新范围见 [P4 工作台记录](docs/gpui-p4-business-workbench.md)。

## 从源码运行

以下是 Electron 开发入口。需要 Node ≥ 22.19，推荐 Node 24。

```bash
npm install
./dev.sh
```

## 文档

- [开发、构建与安装](docs/development.md)
- [功能说明与限制](docs/feature-contracts.md)
- [开发约定](AGENTS.md)

[MIT License](LICENSE)
