# GPUI P0：随包 Node、SDK 子进程与 PTY 设计

状态：P0 静态设计，随包 Node 策略沿用已批准决定；具体构件、SDK 适配与平台发布门尚待实现和验证。资料访问时间：2026-11-02 UTC。本文的版本号是可追踪候选，发行前重新核验安全公告和构件；本次未运行 Node 构件、原生模块或 GUI。

## 1. 候选与上游证据

- Node **v24.22.2** 作为首个固定候选。[Node 官方版本索引](https://nodejs.org/dist/index.json)记录其发布日期为 2026-10-27、LTS 代号 Krypton，并列出 Linux x64/arm64、macOS x64/arm64、Windows x64/arm64 构件；[该版本下载目录](https://nodejs.org/dist/v24.22.2/)和[校验清单](https://nodejs.org/dist/v24.22.2/SHASUMS256.txt)提供具体文件。索引中的 `modules: 137` 是上游版本元数据，实际 `process.versions`、模块加载与兼容性待目标平台验证。
- [Node 官方维护计划](https://github.com/nodejs/Release/blob/main/schedule.json)记录 v24 自 2026-10-20 进入维护期，计划于 2028-04-30 结束支持；日期可能调整。官方 [v24.22.1 发布说明](https://nodejs.org/en/blog/release/v24.22.1)明确标为安全版本，列出多个 TLS、DNS 等安全修复；[v24.22.2 发布说明](https://nodejs.org/en/blog/release/v24.22.2)及发行前公告须一并审查。索引的 `security: false` 描述该次发布的分类，单凭此字段无法判定版本安全状态。此候选未宣称安全最新或无已知漏洞。
- [node-pty v1.1.0](https://github.com/microsoft/node-pty/blob/v1.1.0/package.json) 的安装脚本先查平台预构建，缺失则 `node-gyp rebuild`；[预构建脚本](https://github.com/microsoft/node-pty/blob/v1.1.0/scripts/prebuild.js)只按平台/架构目录是否存在判断，故本设计额外要求记录实际来源和加载结果。[binding.gyp](https://github.com/microsoft/node-pty/blob/v1.1.0/binding.gyp)使用 node-addon-api，平台分支包含 Unix pty、macOS spawn-helper 和 Windows conpty/winpty 组件。Node-API 的潜在跨版本稳定性须与实际全部构件和依赖逐一核验，现有 Electron 模块与目标 Node 构件分开生成、分开验收。

## 2. 已审查的现状和迁移入口

| 入口 | 静态事实 | 迁移要求 / 归属 |
| --- | --- | --- |
| 普通 Agent | `src/main/agent/agent-bridge.ts` 的 `RpcClient` 使用 `pionRuntimePath()`；`agent-runtime.ts` 启动 `agent/runtime-host.ts`，后者建立 SDK services 与 SessionManager。 | P1 Node 宿主负责固定可执行文件与真实 cwd、session、permission、扩展参数的传递；保留 factory、RPC、权限和实际进程收口。 |
| 工作流 | `src/main/workflow/runners.ts` 的 `RpcClient` 使用 `piCliPath()`、角色 worktree 和受限工具集合。 | P1/workflow 负责同一随包 Node 注入，保留权限、角色、独立 cwd、取消及退出门。 |
| SDK RPC | 仓库锁定 SDK 1.4.0；静态阅读本机 Pion 所附同版本 SDK 的 `dist/modes/rpc/rpc-client.js`：`spawn("node", [cliPath, ...args])`，环境合并 `process.env` 与选项，公开 options 含 `cliPath`/`cwd`/`env`，未见 node 可执行文件选项。此资料并非目标打包构件验证。 | P1/SDK 集成人先向锁定 SDK 增加受支持的 `nodeExecutable` 选项并固定补丁或上游版本；明确向 `spawn` 传绝对路径且 `shell:false`。同版本源码、API 和产物须核对，保原 RPC 事件及 `process-exit.ts` 对真实 handle/stdio 的收口适配。仅设置 `cliPath` 或依靠 PATH 优先级无法锁定运行时。 |
| 插件管理 | `src/main/plugin-manager.ts` 的 CLI 路径调用 `execFileAsync('node', [piCliPath(), ...])`，cwd 为 `homedir()`；另有 SDK 包管理分支。 | P1/商店负责通过同一可信 executable resolver 显式调用；插件安装依然是单独的用户动作，包管理器和其派生工具须逐项盘点。 |
| 构件与路径 | `src/main/pi-runtime.ts` 将 Electron `app.asar` 路径改到 unpacked；`electron.vite.config.ts` 生成 `agent-runtime.mjs`；`electron-builder.yml` 解包 `node_modules` 和 `out/main`。 | P1/发行负责产出真实目录中的入口及共享 chunks、依赖和 CLI；GPUI 安装路径独立建模，保留 Electron 对照路径，勿把 asar 重写作为通用路径解析。 |
| PTY | `src/main/terminal-service.ts` 动态加载 `node-pty`，按打开时真实 cwd 选 shell；隐藏保留进程，close 发送 kill，未知退出占用删除门。 | P6 终端 owner 在 Node sidecar 承接所属窗口与同等语义；用户系统权限与 Agent 授权各自独立。 |
| 其他子进程 | `git/process.ts`、`command-runner.ts`、ComputerUse helper 等另行启动外部程序，部分依赖系统 PATH。 | P1 启动清单区分 Pion 自有 Node 入口与用户工具、Git、shell、MCP、npm 等外部进程；后者保原语义与授权，逐项核验继承环境，禁止泛化成全部随包 Node。 |

SDK 补丁是关键依赖：需覆盖普通 Agent 与 workflow 两处，并在入口保留 SDK 1.4.0 身份及既有能力/生命周期约束；补丁维护和上游合入结果由 SDK 集成人跟踪。插件 CLI 明确使用相同 resolver。故意移除系统 PATH 的依赖测试与真实路径回执均待授权执行；SDK 无合适 API 时，发行门保持阻塞，避免进程级改写 PATH 影响 Git、shell、MCP 和用户工具。

## 3. 分发、路径与安全更新

1. 发行负责人维护机器可读锁定清单：Node 精确版本、平台/架构、官方归档 URL 与文件名、SHA-256、发布签名 key 指纹及可信来源、许可/SBOM、node-pty 版本及构件身份。每次构建从 [Node 官方发布目录](https://nodejs.org/dist/v24.22.2/)获取构件；依[上游验证说明](https://github.com/nodejs/node#verifying-binaries)用独立核实的 release key 验签 `SHASUMS256.txt.asc`，再对精确目标归档核对 SHA-256。下载路径或清单本身的 HTTPS 与校验和单独存在时均需签名信任链补强；签名或摘要异常拒绝打包。
2. 建议布局以安装根为界，Linux `lib/pion/runtime/node/bin/node`、Windows `runtime\node\node.exe`、macOS `Pion.app/Contents/Resources/runtime/node/bin/node`；对应 `app/` 保存 sidecar、SDK runtime、CLI、共享 chunks 和匹配 `node-pty` 包。布局是待实现方案，Linux AppImage 挂载路径、deb、Windows NSIS 及 macOS bundle 的真实落点由各发行 owner 验收。
3. GPUI 启动器从其受信安装根推导绝对 Node 与入口路径；校验路径归属、常规文件、架构/预期元数据及安装完整性，异常显示原因并停止服务启动。Windows 直接传 executable 和 argv，核验空格、Unicode、长路径及真实路径语义；禁止通过 shell 拼命令。安装目录及更新目录按平台设置权限，处理符号链接/reparse point、替换竞态；校验和无 OS 隔离承诺，同账户恶意篡改风险单独评估。
4. Linux 发布同版随包 Node 与原生模块并记录 glibc/最低发行版要求；Wayland 为界面目标，与 PTY 依赖分开检查。Windows 对签名后的 EXE、DLL、`.node`、helper 和安装器核 Authenticode 链；macOS 对内嵌 Node、`.node`、helper、bundle 按内到外签名并经 notarization/stapling 验证，检查 hardened runtime、架构和 entitlement。具体签名工具、证书与发布账号由发行 owner 确定，签名流程须尊重上游二进制再签与最终摘要变化。Linux 包签名/发布渠道验证同样需明确受信公钥和发布方。
5. 在隔离构建区固定依赖并产生平台构件与 SBOM，记录 SDK 补丁身份、原始归档摘要及最终产物摘要。正式升级先核 Node 安全公告、兼容性和许可证，执行每平台回归与签名，再以版本化完整目录暂存/验证，待旧 sidecar、SDK writer、PTY 和 stdio 真实收口后切换；失败保留先前完整版本及用户数据，未知收口隔离。回退前评估安全漏洞和数据 schema 兼容，缺少兼容证据时阻止自动回退；旧版资产保留策略按安全公告复核。发布、更新和安装分别取得授权。
6. 安全负责人订阅 [Node 安全公告](https://nodejs.org/en/blog/vulnerability)、发布索引及 node-pty/SDK 通知；每次发行重新核对 CVE 与维护期，严重问题触发应急升级评估、定向回归和发布决策。维护期结束前安排受支持大版本迁移；安全问题、签名来源、许可证与架构缺口均进入阻塞清单。

## 4. node-pty 构件与平台门

- 在隔离构建环境锁定 `node-pty` 和 `node-addon-api` 依赖图，分别生成 GPUI Node 与旧 Electron 构件，避免共享被后者 ABI 重建的目录；记录 Node headers、运行时 Node-API/模块版本、构建工具链、架构、预构建或源码编译来源、helper/DLL 列表及摘要。若采用上游预构建，先核文件清单、来源与兼容性；否则使用目标 Node headers 构建。各路径在实际目标系统加载验证，缺一项保持该目标未发布。
- Linux：核 x64/arm64、glibc 基线、`libutil`、可执行权限与实际 PTY 打开/IO/resize/退出；musl 单独归档和构建，明确支持前保持未发布。Wayland 可用性由 GPUI 验收负责。
- Windows：核 x64/arm64、ConPTY/必要依赖、可支持的最低 Windows 版本、helper/DLL 路径与签名；验证 shell 的 Unicode、resize、关闭及进程树真实收口。Windows ARM64 Node 有官方归档，node-pty 对应构件和目标平台支持另查，不由 Node 归档推定。
- macOS：核 arm64/x64 原生架构、spawn-helper 可执行权限、代码签名、hardened runtime、notarization 和系统版本；通用包如采用须单独检查所有 nested 产物架构，真实机器验证另获授权。
- P6 样本门：隔离 profile 与受控空目录运行合成 PTY 样本，覆盖输出、输入、尺寸、退出、并发、长路径、cwd 绑定、面板隐藏/关闭和未知收口；与 UI 输入/IME 及安全语义分开验证。kill 发出、逻辑关闭或超时均需和实际退出凭证分开记录；无法建立正面收口时保留隔离。

## 5. 隔离 profile 与迁移设计

- P1 宿主显式传入独立 userData、SDK agent root、session 实际根、包配置、cache、临时目录和日志；逐条追踪 SDK runtime、ProviderAuth、CLI、workflow、包管理器及派生环境。读取现状见 [P0 数据根初查](gpui-p0-paths.md)。`SessionManager.create(root)` 的真实归属应沿 SDK 实现及运行回执核对；单设 `SESSION_DIR` 无法作为其已生效的证据。
- 新旧应用、CLI 和其他 writer 未接入同一可验证准入协议时保持独立根；项目 cwd 与用户 shell 仍可能访问系统账户资源，隔离 profile 只约束明确接入的应用数据路径。ComputerUse 同账户 marker 保持原共享协调域和原许可规则。
- 验收先用空目录、合成会话及受控替身核对实际打开路径、环境、未预期写入和退出；真实性能、认证、模型请求、真实插件安装及用户数据另获授权。默认无自动登录或认证源读取；原源复用、单独登录及 refresh 写回均单独确认，禁止默认复制或链接凭据。
- 未来显式导入按 [计划第 9 节](../migration/gpui-migration-plan.md#9-数据与回退)逐域审批：读取前确认源和 writer 收口，备份并校验真实身份、版本及 lineage；usage 先 capture 并保全去重证据，暂存新根后原子发布并记录结果。坏读、未知锁/收口或保存失败保留源及恢复证据；禁止按 PID、年龄或重启清锁，禁止重放模型/工具副作用。旧 profile 和浏览器 partition 保留，清理另获授权。

## 6. 阻塞、责任与验证状态

| 待核查项 | 责任 | 完成证据 |
| --- | --- | --- |
| SDK 显式 Node 路径 API/补丁和退出适配 | P1/SDK 集成人 | 目标构件源码、完整入口矩阵、绝对路径/无 PATH 依赖和真实 exit/stdio 收口回执 |
| 签名信任链、锁定清单、安全监控与更新回退 | 发行/安全 | 验签日志、SBOM、制品摘要、签名/公告和完整版本切换演练 |
| Node、PTY 与平台构件及 helper | P6/各平台发行 | 每架构构建来源、动态加载、PTY 样本、权限与签名报告 |
| 隔离 profile 与实际路径/单写者 | P1/数据 | 合成目录路径回执、异常收口与迁移/账本回归 |
| Linux Wayland、Windows/macOS 实机和产品质量 | 各平台 owner | 分别经授权完成、记录系统版本和限制；缺证据的平台保持未发布 |

本轮仅静态阅读源码及公开资料，未核验下载二进制的签名或摘要，未执行构建、测试、安装、GUI、认证、模型调用或用户数据操作。