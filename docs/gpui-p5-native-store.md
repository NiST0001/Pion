# P5：浏览器退出与原生插件商店

## 状态

P5 实现已交付，任务 #6 按实现完成收尾。按用户决定，G5 与 G4 留待后续 UI 迭代联合验收；实现完成、回归源码和实际验收分别记账。

本次仅修改源码、编写回归和静态检查。未执行类型检查、测试、构建、GUI、目录联网、系统浏览器调用、SDK/包管理器安装或卸载。P4 的完整回归、Rust 和构件收据仅覆盖各自冻结快照，未扩签本次 P5 改动。现有暂存合并与未暂存修改保留，未提交或发布。

## 浏览器与布局

- 删除 React BrowserPanel、BrowserNavigationContext、浏览器样式、App 菜单/面板/拖排入口、网页商店标签及 JSX webview 声明。
- Electron 对照宿主设置 `webviewTag:false`；`browser-security.ts` 拒绝所有 attach，并关闭意外 guest，不创建 partition/session。
- Dock 当前 schema/key 为 v3。严格读取 v1/无版本四槽格式与 v2；完整验证旧树后剪除 browser，折叠单分支，保持其他叶的比例、相对顺序和显隐，按既有规则补提交图。
- 读取迁移不写回。仅显式布局操作保存 v3，旧 v1/v2 key 保留；坏读/非法树显示安全默认，初始挂载不覆写原缓存。旧 guest cookie、缓存和 partition 文件保持原样。
- Rust HistoryBrowser 是会话历史读取器，与网页容器无关。

## 系统外链

`shared/external-link.ts` 统一普通外链验证：至多 8192 UTF-8 字节、显式 HTTP(S)、无内嵌用户名/密码、无控制字符或反斜杠。

React 普通 Markdown 和商店详情仅由点击、中键或键盘激活调用 typed `openExternalLink`；只读子会话继续禁止导航。shared IPC/API、preload、window 领域注册与组合入口贯通，核真实窗口/主帧及异步所属，错误返回通用提示，无 `window.open` 或内嵌网页回退。

GPUI 普通链接沿原 HistoryResourceIntent/receipt → RemoteOpen → NativeSystemUrlOpener。helper 由组合入口显式注入，缺服务显示 unavailable；URL 验证复用共享规则，实际 helper Promise、owner、进程/stdio 收口保持原门。原资源页较小预算继续保留。OAuth 沿提供商专用操作/URL/取消通道，普通链接接口无认证授权。

## 原生插件域与界面

- GPUI `PluginsPanel` 为工作台常驻第九页：目录、已安装、手工来源；搜索/分类、8 项分页、详情、精确 source、已知下载量、安装状态未知、错误及过期缓存分别显示。
- `plugins` 是全局域，`target:null`，独立于会话选择；连接 epoch 与页面意图仍核对。客户端使用稳定正 local incarnation，不借会话 revision 授权。
- `snapshot` 仅读缓存；显式目录打开/刷新才抓取目录，已安装读取独立。TS 与 Rust 分别维护 catalog/installed 读取 lane，prepare/apply 共用 mutation lane；关闭页面退休显示及确认票据，真实 pending 继续持槽。
- `prepare` 冻结当前 owner、用户级 scope、action/source，返回一次性票据；只有后续明确 `apply(confirmed:true)` 消费原票据并再次守真实 dispatch。首次 scope 由 matched prepare 回执接纳，既有 scope 拒绝替换。
- 安装可能执行第三方代码并修改当前 Agent 用户级包配置；确认显示 source、作用域和风险。项目级安装暂未接入。相对来源沿当前宿主固定 HOME 解析，包配置沿固定 SDK agentDir。
- 安装状态仅取真实配置读取或原操作事实。失败保成功缓存并标未知/过期，不补造已安装或已卸载条目；partial/unknown 保 operationId，提供显式查询，无自动重装/回滚。
- Electron 对照商店同样退出网页模式，使用风险确认、精确 source 和独立安装状态读取；普通包日志不返回 UI。

### 协议与生命周期

共享定义为 `shared/desktop-protocol/native-p5-plugins.ts`；Node adapter 为 `host/native-p5-plugins.ts`。操作为 `snapshot/catalog/installed/prepare/apply/operation/open`，响应按 `kind` 区分。完整目录保 host 私有，页上限 8 项/28 KiB，身份字段保精确值，有界描述仅作显示。

PluginManager 复用原 Pi CLI/SDK 包管理器：

- 目录为官方 HTTPS 数据抓取，有限同源重定向，正文 4 MiB、至多 2000 项；HTML 只解析白名单数据，无隐藏网页回退。
- 真实 fetch/正文/cancel Promise 共用 pending；期限仅请求 abort，失败保旧成功缓存。安装读取与配置作用域不触发 SDK Agent、认证或模型。
- 固定首次采用的 SDK 根、HOME 和 Node；坏配置在安装派发前拒绝。CLI callback 与 child close、SDK 包管理 Promise 与 settings.flush 实际收口后才结束所属操作。
- 对外安装结果/错误为通用文本，原错误仅保私有 cause；不将 npm/Git 原始日志、私有仓库 URL 或设置路径诊断拼入 UI。
- 成功包变更通过 `AgentBridge.notifyPluginResourcesChanged()` 登记既有 runtime 的资源 generation，不改偏好 revision、不启动新 backend。重载复用原同会话能力应用门，等待所属 SDK RPC、检查点、完成监听器及交互收口，优先下一 FIFO；重载期间新变更继续 pending，未知 runtime 不自动重启。
- Node 组合入口显式装配 manager/作用域/owner/opener/资源通知，并将 manager shutdown 纳入 producer 收尾；默认只读入口保持拒绝所有业务域。

## 静态检查与剩余门

已检查静态 diff、旧活动浏览器符号退出、当前 Cargo package names 与 Node 依赖声明；本次未新增嵌入式网页引擎依赖。Electron 对照依赖仍保留，最终零 WebView 构件/运行证明沿 P7，静态盘点未替代实际构建。

已编写布局迁移、guest 拒绝、Markdown/外链 IPC、目录与 manager、原生协议/确认/分页、资源应用及 Rust 面板回归源码，均未执行。

后续联合验收保留：新源码 types/回归/构建、v1/v2 重复导入/坏读、商店键盘/IME/焦点和独立滚动、离线/格式变化、确认退休及真实 pending、包安装/卸载/保存失败与资源应用、普通链接/OAuth、候选依赖与最终包/运行层零 WebView。真实联网、第三方代码安装、认证、系统调用及发布各自明确准入，旧未知实例和旧数据保持原约束。
