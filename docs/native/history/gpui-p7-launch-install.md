# P7 候选启动与并列安装维护

状态：源码交付；#71 隔离维护回归已执行，真实发行候选及 G7 待独立授权验证。历史启动取证范围见下文。

## 入口与默认行为

- `scripts/native-launch.mjs`：纯 `prepareNativeLaunch`、argv/env 映射、显式 `launchNativeCandidate`；原安装/卸载计划 API 保持只规划。
- `scripts/native-install.mjs/-cli.mjs`：独立 Linux 本地开发候选维护；`createNativeInstaller` 构造零 IO，inspect 为纯计划，install/upgrade/uninstall 分别响应明确动作。所有结果 release blocked。
- `scripts/native-launch-cli.mjs`：唯一动作 `--plan` 或 `--launch`；空参数返回 pending。导入模块、构造计划及 `--plan` 均无文件读取、探测或子进程。
- `tests/native/native-launch.test.mjs`：合成 manifest 与注入 EventEmitter/process factory；无真实进程或 profile IO。本轮未执行。

未来经单独授权，由用户手动选择动作：

```text
node scripts/native-launch-cli.mjs --plan \
  --candidate /explicit/candidate \
  --user-data /explicit/native-profile \
  --sdk-agent-dir /explicit/native-sdk \
  --legacy-root /explicit/legacy-profile \
  --mode read-only
```

`--launch` 使用相同显式路径；该参数只代表未来操作者的启动意图，本轮未调用。交互需 `--mode interactive`，可选 `--cwd`、`--actual-home`、`--notification-executable`。计划保 pending，release 固定 blocked。CLI 无安装、自动选择默认客户端、兼容回退或 `--make-default` 分支。

## 路径与运行时身份

`candidate`、`userData`、`sdkAgentDir`、`legacyRoot` 必须显式绝对路径。profile 与 SDK 配置根独立，和候选/旧数据根双向隔离。构造仅做词法检查；执行时解析现存祖先的真实路径，再检查别名隔离。无默认 HOME 推导、目录创建、auth 复制/软链、旧数据写入或凭据迁移。

显式 launch 首先通过 `checkNativeCandidate` 复用完整 manifest/file allowlist、字节 hash、二进制目标 header、Node probe 元数据、SDK patch、单批 bundle 及 P6 PTY 身份检查。此检查仅读文件；候选 Node、GPUI 与 addon 均无 probe 执行。随后直接 argv spawn 已核 GPUI 路径，无 shell/build/install。

布局来自 `buildNativeArtifactLayout`：

| 身份 | 私有候选位置 / 传递方式 |
| --- | --- |
| manifest | `native-runtime.manifest.json`；Node launcher 检查，保存在 command.layout |
| Node | `node/bin/node`；`--node` |
| 诊断 | `service/diagnostic-sidecar.mjs`；`--sidecar` |
| Agent | `service/agent-sidecar.mjs`；`--read-only-entry` |
| Profile | `service/profile-sidecar.mjs`；layout 显式记录，沿既有组合使用 |
| Runtime | `service/agent-runtime.mjs`；`--read-only-runtime-entry` |
| Policy | `service/policy-client.mjs`；layout 显式记录，单批共享模块保持原导出/身份 |
| 数据迁移 | `service/data-migration.mjs`；独立 factory entry，启动过程保持未调用 |

Rust argv 仅使用当前 parser 已支持 flags；没有新增 manifest/profile/policy flag。`--read-only-user-data` 与 `--read-only-sdk-agent-dir` 分别保持业务配置根，`--read-only-cwd` 可选。`--interactive` 仅显式 interactive 计划添加。

SDK 代码根固定 `service/node_modules/@earendil-works/pi-coding-agent`，和配置/认证根分开。只有 manifest 列出实际 `pi-ai/package.json` SDK 文件时，同时添加 `--catalog-coding-root`/`--catalog-ai-root`；完整 catalog 自身沿原固定 SDK/hash 校验门。缺 ai 时省略 catalog flags。

Node PTY 只在 interactive 且候选 P6 status 为 candidate、完整检查核同一 `manifest.node` 后传 `--node-pty-root`。read-only 始终省略 PTY/通知 helper，显式只读通知参数前置拒绝。

环境仅白名单保留 Wayland/display/font/GPU 连接与 locale。继承的 PATH、HOME、NODE_OPTIONS、SDK/config root、Electron 与 ComputerUse development/fixture 开关均清除；只有独立显式 `actualHome` 才传 HOME。HOME 仅描述用户 shell 环境，Agent 凭据仍沿明确 SDK 根。系统 helper 使用显式绝对路径。

## 生命周期与收据范围

launcher 返回原 `child`、command、`receipt()` 与 `settled`。观察原 child error/exit/close 及全部存在的 stdio error/close；输出仅 drain，原始内容无日志投影。缺实际 exit、信号退出、错误、缺期望 stdout/stderr 或未知 code 均保 unknown。等待期间一直 unknown，无超时伪造释放。

`process-closed` 仅表示所属 GPUI child 零码 exit/close 与已观察 stdio 关闭，provider/费用、Node backend、文件事务与其他实例保持各自原事实。正常 Window close 沿原 Root→Node owned stop/FD3/真实 pending 屏障。launcher 无 IPC stop、kill、旧实例 cleanup、自动重启或进程终态推断接口。

候选 hash 是读取瞬间的快照，后续路径/目录更换、supplied probe 真实性、动态模块、驱动与运行表现继续保 G7/发布门。现有本地维护器保私有目录与协作维护锁，受信签名、不可变发行目录及检查至 spawn 的非协作路径替换抵抗仍保 G7/发行门。

## 并列安装、升级与卸载

`planNativeInstallation` 仅生成深冻结提案：显式新 prefix、其下独立 versionDirectory、候选文件映射与入口名 `pion-native`。prefix 与候选/旧数据/profile/SDK 根隔离；完整 manifest 语义验证拒越界/敏感路径。新版本建议并列目录，旧版本原样保留。

原提案 API 始终 blocked。新增维护器的未来本地 apply 需要独立授权，和正式发行分层；现 `pion`/Electron、desktop entry 与默认 profile 保原样。手填“已验收”JSON 对 release blocked 无影响。

`planNativeUninstall` 仅列该 versionDirectory 下 manifest 声明的程序文件及 manifest 本身。该计划只是待核所有权列表；实际维护入口通过 prefix 维护锁协调同类操作，并另核原文件身份和字节。用户 profile、SDK sessions、旧 partitions、凭据、其他版本与现客户端入口全部保留。无目录递归删除或旧版本清理。

### 维护 CLI（真实候选操作未执行）

维护配置必须显式给 `candidate/prefix/installationId/legacyRoot/userData/sdkAgentDir/actualHome/cwd/mode`。全部路径规范绝对，prefix 与候选/旧源/profile/SDK 根双向隔离，真实祖先拒 symlink。installationId 限安全 basename，版本目录/launcher/安装及移除记录均须全新，历史 ID 保留记录后继续拒复用。

未来授权后的调用形式：

```text
node scripts/native-install-cli.mjs --plan --config /explicit/install-config.json
node scripts/native-install-cli.mjs --install --authorize-local-maintenance --config /explicit/install-config.json
```

升级用 `--upgrade` 和全新 ID；卸载用 `--uninstall --authorize-local-maintenance` 及原绑定配置。卸载保留原 `candidate` 字段作为绑定身份，仅读已装目录，原候选可移走。卸载前须退出该版本及其辅助进程，停止其他会使用或修改该安装的写入者，并保持停止直至维护完成。维护锁只约束参与同一协议的维护操作，不提供进程退出凭证；profile writer marker 不在卸载操作范围内。当前 apply 限 Linux 同架构。以上 CLI 仅维护显式 prefix，无包管理器、全局/个人目录探测、桌面注册或默认切换。

- install/upgrade 复用完整候选检查和 prepare；`prefix/versions/id` 与 `prefix/bin/pion-native-id` 并列，原版本不动。候选逐文件 wx/write/sync/原 close、完整目录 sync；固定 launcher 使用绝对已装路径和显式 profile/SDK/HOME，清除任意 Node/ComputerUse/认证根环境继承，无源码树/外部 helper 回退及默认入口修改。
- 每 prefix 独占 wx `.native-maintenance.lock`，实例 pending 单槽；已有/未知锁不按 PID/年龄清除。安装 inventory 记录版本、绑定 profile、原 dev/ino/hash；部分失败留实际文件，不自动重装/回滚/补清。
- uninstall 持维护锁检查既有移除收据、已装 manifest、完整 allowlist、原 launcher 和 inventory 中的 hash/inode，并在逐项删除时复核锁与文件身份。unlink 持原 FD 并核 nlink，目录以非递归 rmdir 移除。仅移除该版本程序树及自有 launcher，保留原安装清单并追加 `uninstalled-<id>.json`。用户配置/auth/SDK sessions/其他版本保持原样。
- 文件 close 或删除身份未知时保留原资源与维护锁，无二次 close 或自动清锁。普通已收口部分失败保留实际文件状态；后续维护重新核对，缺文件或冲突继续拒绝，无强制恢复模式。移除收据仅记录程序文件移除。

### #71 隔离回归（历史快照）

Linux 定向用例 `tests/native/native-install.test.mjs` 在临时 HOME/XDG 与显式临时 prefix 下，经 CLI 入口执行计划、合成包安装、并列升级和实际文件卸载。合成包替代发行构件校验/复制端口；合成 ESM guard 经真实导入路径竞争临时 profile 的独占标记。测试验证选定版本树/启动器彻底移除、原清单和移除收据保留，以及其他版本、无关入口、原 desktop entry、配置、凭据、会话和旧数据原样存留。未知 writer、未列文件、同字节替换的 inode 以及既有移除收据会阻止删除。全程无真实候选执行、系统激活、包管理器或宿主安装。

## 平台及剩余门

当前执行路线限定 Linux Wayland，目标必须和实际 launcher host platform/arch 一致。Win/mac 的 PE/Mach-O 文件格式与布局 metadata 支持保原范围；运行时、GUI、DLL、签名与安装验收继续 pending。

G4–G7 联合 UI、真实 ABI/PTY/GPU、字体/素材/依赖许可、构件真实性与目标平台、零 WebView、数据导入/回滚、性能及官方发布授权均为硬门。真实认证/模型/费用仍各自准入。P7 实现源码和 G7 验收分层，源码任务 #8 与后续 G7 验收任务 #20 分开跟踪。
