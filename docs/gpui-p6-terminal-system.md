# P6：终端与系统能力实现

## 范围与状态

P6 源码实现已交付；G6 与平台实际验收留待后续 UI 联合工作。本次只阅读/编辑、编写回归及静态 diff，未执行 types、测试、构建、GUI、Node probe/addon require、真实 PTY、剪贴板/选择器/保存、通知或安装。P4 冻结通过计数未扩签到 P5/P6 新字节。

## 终端

- `main/terminal-service.ts` 继续为唯一 PTY owner；Electron bind 与 Node bindOwner 共用实现。Node 必须显式注入私有 ABI loader，无配置 snapshot 显示 unavailable，拒绝 fallback 共享 node_modules/Electron。
- 固定实际打开 cwd，捕获项目成员/目录身份并在异步 addon 准备后的 spawn 边界复核。隐藏保进程；8 活槽（含 closing）与独立 8 退出快照 LRU 保留。关闭等待原 onExit；其证据范围沿原 PTY API，子进程树/全部 OS stdio 状态仍独立。
- 新 `terminal` business 域全局 target:null；snapshot/open/read/write/resize/close 严格参数，lane 的 terminalId 由原 owner 私有记录确认。Git/工作树事务查询实际 PTY/opening/closing，SDK Agent 审批与用户系统 shell 权限分开。
- 每项有界 journal 至多 128 段/256 Ki 字符，正常连续读取为真实 delta，慢消费者丢失时明确 reset/lostOutput；冻结 cursor 分页每页 15 KiB，seq 仅原更新凭证。无原 PTY event 跨 G1 泛洪，原 shell 文本只沿终端页显示。
- `p6_terminal.rs` 复用 alacritty_terminal 与 P2 画布/选择，常驻 Term/parser；支持 ANSI、Unicode 宽字符/组合字符、替代屏幕、3000 行 scrollback、resize、明确 IME 缓冲发送及方向/Ctrl/Alt/应用光标/bracketed paste。OSC52、URI、标题等外部效果丢弃；仅受限引擎 DSR/DA 回复，历史重放不产生设备写。已接基本 F1–F12，扩展功能键修饰、鼠标上报与 Kitty 协议仍未覆盖。

## 系统能力

- `p6_system.rs` 使用真实 GPUI 端口：文本剪贴板显式读取/本地预览/插入与复制；原生文件选择结果经原 attachment/reference prepare，捕获真实草稿/IME/光标/资源/owner/选择代际，拒绝旧回执覆盖。
- 剪贴板图片当前为 Linux 静态 PNG 子集：明确读取 → 本地 metadata 预览 → 用户选全新 PNG 保存路径 → 0600 wx 发布 → 原 Node 附件 prepare。上限 2000 px/边与 8 MiB，完整 CRC/解码、像素预算与有界重编码；无默认项目/临时路径，无覆盖或自动重试。原图字节留本地文件/Node 私有 Store，G1 仅路径 metadata/opaque 附件收据。
- 第一次写之前复核原意图；已开始的写/sync/单次 FD close 继续收口。已保存文件与草稿采用分层；失败半文件保留，未知 close 持原记录与 busy，Root 退出等待真实任务，不逻辑释放。
- 最小化、最大化复用 GPUI Window；关闭沿原 CommandWindowClose→草稿 freeze/保存→实际 Node/profile 关闭屏障。系统 appearance 只观察/显示，保持用户既有 theme ID、圆角、焦点及显式 reduced-motion/forced-colors，毛玻璃默认关闭/实色回退，无系统辅助功能自动探测承诺。
- 通知复用原 Bridge 正常完成/权限监听器与有界 formatter，完成开关及原 pending request 对象在真正派发前复核；仅显式配置 Linux notify-send 兼容 helper。等待原 child exit/close 与所有 stdio 关闭，期限只记失败，不 kill/重试/释放未知槽。提交 helper 未证明桌面显示，无点击唤起回调；缺配置可见 unavailable。
- 新宿主 ComputerUse 保持关闭；原开发开关/原图 taint/facade/helper/GPU 安全门与真实模型/输入闭环保持独立。

## 配置与 ABI

`nodePtyRoot` / `notificationExecutable` 为可选绝对路径，经 dev-runtime → 显式 interactive CLI → Rust ReadOnlyPaths → Node service。仅缓存配置不会启用业务；完整隔离路径与 `--interactive` 才传 helper，默认只读/诊断禁止配置服务。终端页先明确刷新 metadata 再打开。

`scripts/native-node-pty-cli.mjs` 调用惰性共享 library，提供显式 `--probe`（所选 Node metadata）、`--prepare`（只暂存已有候选）、`--check`（hash）；构造无 IO，原生加载仅显式 open。核 Node version/modules ABI/platform/arch/executable hash 与 manifest/JS/addon/helper hash；不运行 npm/electron-rebuild、不改共享依赖，候选声明与真实 require/PTY/发行验证分开。

## 待验矩阵

新增纯 mock/parser/receipt/CLI 回归源码尚未执行。保留新 types/测试/build、原生 UI 字体/IME/选择/滚动/高输出、真实终端退出/多 cwd/Git 拒绝、剪贴板格式/PNG 保存/草稿 ABA、系统 picker 焦点/取消、通知效果与故障、Node ABI/helper/DLL、窗口退出及最终包验证。Linux Wayland 为首轮；Windows/macOS 启动、路径、PTY、进程退出、字体/IME、通知与打包分别未验，缺端口保持 unsupported/unavailable。G6 待联合验收；G7/许可/最终零 WebView 构件与运行门保留。
