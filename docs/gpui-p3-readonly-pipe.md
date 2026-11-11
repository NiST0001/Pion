# P3：真实继承管道与业务只读门

> 本文保留阶段历史与当时证据。P3 已按冻结范围完成，最新 G3 三门签收及移交项见[最终记录](gpui-p3-g3-acceptance.md)。

## 当前结论

已完成并验证 Rust → 系统 Node → 现有业务 sidecar 的显式只读连接及真实收口。后续批次已接入 GUI 只读 owner/元数据页与退出屏障，并完成 Linux 历史快照、分页/索引服务及 Rust 文本投影的离线构建/回归。默认启动器仍使用诊断 sidecar，合成聊天页仍为进程内回环；业务连接须完整显式路径及用户点击。后续已接入历史正文/索引 GUI，用户确认文件元数据及长正文加载；截图中的索引重叠修复与余下阅读验收见[后续记录](gpui-p3-history-browser.md)。

两批验证均经单独授权，范围为离线构建、定向 Rust/Node 回归、node/test 类型检查、临时打包及隔离只读进程验收；无 GUI、认证、模型、Agent 工具、PTY、安装或联网。业务 sidecar 加载现有 SDK 模块，SDK client 创建由只读工厂独立拒绝。新增 GUI、历史阅读接管和执行安全交互继续待验，G3 保持未签收。

## 接线与约束

- `native/gpui/src/lib.rs`：复用 headless wire/client 库；主 GUI 与内部探针共用，避免复制协议实现。
- `agent_client.rs`：`ReadOnlyPaths::validate` 只检查路径形状；明确 `spawn` 才校验常规文件并创建 guardian/child。Node、entry、userData、SDK root、runtime entry 全部显式绝对路径，无 shell/PATH 查找或默认配置根。
- 子进程 `env_clear`，只注入所属 SDK root 和由显式 userData 派生的私有 HOME；没有继承 NODE_OPTIONS、认证或桌面控制环境。真实 guardian 在 child spawn 前建立，持有 Child、读写线程及真实 pending。
- command/writer/接收队列有界；写线程在退休后跳过尚未实际写入的普通帧，仅允许严格握手及关闭控制帧。输出饱和或协议错误退休准入、关闭所属 stdin，并继续 drain 等待实际结束；不自动 kill、重启、清 marker 或换根。
- `next_timeout` 仅结束等待；`request_shutdown` 仅发出意图。`CloseReceipt` 构造私有，仅在正常 child exit、有效 stopped、stdout/stderr EOF、writer 完成及全部 I/O join 后产生。未回复请求数单列，不伪造其成功结果；错误或未知走 `CloseFailure`，保留诊断根。Drop 退休 owner，guardian 继续持有实际资源；GUI 组合入口在 App.run 返回后执行无期限实际等待屏障，诊断关闭失败同样执行。GPUI quit hook 仅发送退休意图，其限时等待独立于真实收口。panic 导致 I/O 归属未知时，guardian reap child 后持续 park，保持退出屏障。
- `agent_wire.rs`：显式 `new_read_only` 才接受 `{kind:'ready',agentEnabled:false,readOnly:true}`；普通 G1/合成模式保持原 ready。关闭期间接纳已经排队的 response/event，拒绝新请求，stopped/EOF 分别记录。
- `src/host/agent-sidecar.ts`：原八个路径参数保持兼容，唯一额外模式是末尾 `--read-only`；未知参数拒绝。
- `agent-read-only.ts` / `agent-service.ts` / `agent-pipe.ts`：模式在任何 await 前捕获冻结；传输和服务各自拒绝白名单外调用，覆盖启动/发送/切换/新建、权限与提问回应、信任、设置、能力、Git、验证及工作流动作。只读 runtime factory 永拒创建 SDK client，构造/状态路径没有 SDK client 预检。普通模式输出/行为保原。

只读请求为 `control.status`、`session.list`、`session.state`、`session.entries`、`permission.pending`、`question.pending`，以及新增 `session.history.page/index`。状态报告 `agentEnabled:false`、`readOnly:true` 与实际白名单。

“业务只读”限定请求能力。参与式 profile marker、Store 初始化/关闭及其实际事务仍沿原 owner；测试仅使用新隔离 profile。它未声明为 OS 文件系统或同账户安全边界。当前无后端可启动，state/entries 保持原义，磁盘历史经独立 history.page/index 接口。

## 内部探针

`p3-readonly-probe` 是独立 headless 开发二进制，默认运行仍为 `pion-native-dev`。路径全由调用者提供：

```text
p3-readonly-probe --node ABS --entry ABS_AGENT_SIDECAR \
  --user-data ABS_FRESH_PROFILE --sdk-agent-dir ABS_ISOLATED_SDK \
  --runtime-entry ABS_ENTRY [--cwd ABS_FIXTURE_CWD]
```

探针仅验证只读 ready/status，可选调用 session.list，再请求 shutdown 并等待真实 CloseReceipt；只打印所属进程与计数元数据，sidecar 原始 stderr 被 drain 而不向 UI/工具透传。无实际根默认值，未知关闭不自动重跑。发布装配及内部探针排除沿 P7 决定。

## 前一批验证证据

- Rust `cargo build --offline --locked --bins` 无警告；`cargo test --lib --bins` 的 28 项普通回归通过。显式真实子进程测试默认 ignored，随后另行指定隔离 Node/entry/root 运行，1 项通过；该项不重复计入普通结果。
- Node 定向 3 文件/25 项通过：普通 G1 pipe 兼容、只读 ready、传输层拒变更、服务层拒变更、模式冻结及禁止 client 创建。
- node/test 两套项目类型检查退出码 0；真实依赖目录只读，类型检查使用此前临时 SDK d.ts overlay 兼容宿主声明，运行时 SDK JS 保原，未安装或修改依赖。
- 临时 esbuild 打包业务 sidecar，真实只读探针先验证空目录，再使用单份明确 synthetic 的 SDK 格式 JSONL 文件验证发现 1 行；这是实际 SessionDiscovery/FS/管道，文件为手工合成，未调用 SDK SessionManager 或模型生成会话。
- 正常回执均为 exit/EOF/join 完整收口、未回复请求 0。独立真实进程回归检查 profile marker 退出后消失、隔离 auth 哨兵保持原样；成功后才删除其专有测试根。未通过 OS 文件访问审计声称所有字节从未被读取。
- 原诊断入口探针继续通过 stopped、child exit 和 stdout close。

首次真实启动失败于 SDK 模块路径工具调用 `homedir()`，清空环境且隔离系统无 passwd 时得到 ENOENT。随后显式注入所属私有 HOME，正向探针与真实进程回归通过；失败实例未计正常关闭，也未按 PID/年龄清锁。Vitest 首次 config bundling 写入只读 `.vite-temp` 失败，改用 native config loader，缓存仍落临时根。

## 日志与未验范围

- Rust：`/tmp/pion-gpui-p2.wdZF0c/p3-readonly-rust-final.log`。
- Node 临时根：`/tmp/pion-p3-readonly.10Kjjfbz/`，含 `node-regression-final.log`、`types-node.log`、`types-test.log`、`real-probe-final.log`、`real-discovery-probe.log`、`real-regression-final.log`、`diagnostic-probe.log`；`real-probe.log` 保留首次失败。
- SDK/profile 与文件样本均在隔离临时根；未触碰原认证源，未进行 GUI/真实 provider、收费、平台兼容、崩溃恢复或发布验收。输出饱和、长期挂起和 I/O worker 创建/异常等完整故障矩阵仍需扩展，未将源码路径当成实进程验证。

## 后续批次：owner、历史与故障门

- `read_only_owner.rs`、`read_only_view.rs`：连接显式发起，按 epoch/ticket/可见代际投影；隐藏继续 drain，保缓存和真实占槽。元数据列表显示最多 64 行，截断与字段显示预算明确标注。构造、切页和状态读取保持无业务启动。
- `main.rs`、`shell.rs`：常驻只读页，默认缺配置时停用连接；`PION_NATIVE_DEV_FIXTURE=readonly` 仅选择该页。内部二进制四项 `--read-only-entry/user-data/sdk-agent-dir/runtime-entry` 须同时提供，可附 `--read-only-cwd`；Node 沿既有显式 `--node`。cwd 使用绝对词法归一化，保 symlink 别名。probe-only 拒绝业务 GUI 参数；开发 launcher 未自动装配这些路径。退出保强 owner，quit hook 发退休意图，App.run 返回后实际等待，覆盖框架 200ms hook 限时。
- `native-history.ts`、`NativeHistoryReader`：target 固定 exact cwd/path/sessionId 与选择代际；Linux 从 `/` 逐级 FD 锚定 no-follow 打开，首次实际 SDK root 固定 dev/ino，前后核目录/路径/FD stamp。根重绑、末轮来源失验、owner 退休永久拒新；unknown close 保 handle 并阻止 profile marker 成功释放。
- 仅读当前 v3 JSONL，严格 UTF-8、重复键、真实 ID/前置父链；完整无换行末行保持原字节。SDK `SessionManager.open` 存在修复/迁移写盘路径，本入口限定公开 `inMemory` 承载已核验 v3，再复用真实 branch/leaf。opaque sourceRevision 来自稳定原字节 hash 与实际 leaf，选择代际仅作显示关联。
- 页游标维持真实分支物理槽；工具/custom/图片等只保安全身份占位，user/assistant 仅文本、实际终态及已有消息时钟。空 final 保留，权限、任务、usage 和私有负载保持关闭。`mode:build` 仅兼容显示字段。Rust 投影核冻结 limit/target/revision，unsupported、正文裁剪与空历史分别表示；后续 GUI 消费者现已接线，完整阅读验收保持独立。
- 单实例单请求；源文件 64 MiB、单行 8 MiB、条目 100000、单行/总节点 100000/1000000、深度 128，响应预留信封后小于 1 MiB。超预算整次失败并保旧显示/源文件。这些仅限原生历史读取，长期账本采集保持独立。完整文件解析与大索引性能、流式 SDK entry 承载仍待优化；其他平台/缺 procfs 或 flags 保闭，无降级路径。

### 本批验证

- Rust 离线 bins 构建无 warning；普通 lib/bins 回归 49 通过、1 个真实进程用例默认 ignored。另行编译并显式执行 4 个故障进程用例及 1 个真实业务只读用例，全部通过；原诊断探针通过。
- Node 定向 7 文件/86 项通过；node/test 两套 types 最终退出 0。首次 types 写默认 tsbuildinfo 遭只读挂载拒绝，随后只将增量元数据导向临时根，保留原失败日志与只读挂载。
- 临时 sidecar bundle 成功。独立 Node 父探针通过真实 G1、SDK inMemory 分支、物理分页/landmarks、revision 变更与旧值拒绝、错误目标拒绝、私有内容白名单、空 final、原始无末尾换行及隔离 auth 哨兵保持。14 请求、18 帧；这是手写 synthetic 文件及真实 SDK/FS/管道，未调用模型或执行工具，也未作为 Rust GUI/G3 证据。
- 4 个真实故障覆盖旧 ready 拒降级、stopped 后截断 EOF 拒 clean、等待结束后原请求仍收到回复、child exit 后后代持 stderr 直至真实 EOF。预期失败 case 的诊断根和 fixture marker 保留；成功 case 仅正面收据后清理。panic 未实触发，仅源码策略回归，长期挂起/创建失败及 GUI 关闭矩阵继续待验。
- 首次直接执行临时 wrapper 遭执行位拒绝，改为 bash 调用原脚本；测试本体只执行一次，沙箱配置保持原样。所有依赖/项目挂载只读，未安装或修改依赖。

日志：Rust `/tmp/pion-gpui-p2.wdZF0c/p3-owner-history-rust.log`；Node `/tmp/pion-p3-readonly.10Kjjfbz/p3-owner-history-{node,types-node-new-final,types-test-new-final,bundle,real-faults,real-business,diagnostic,real-history}.log`。真实故障诊断根 `/tmp/pion-p3-readonly.10Kjjfbz/p3-owner-history-real.EPHIf9Ka/` 保留 old-ready/truncated-eof 的预期失败证据。

后续 GUI 已实际启动并确认历史加载，索引摘要重叠已有源码修复；分页/阅读保持与正常退出继续待验。下一步沿[真实历史 GUI 记录](gpui-p3-history-browser.md)完成该闭环，再推进项目/worktree、backend/branch/事件身份正规化及最小执行安全交互；真实派发继续关闭，G3 保持进行中。
