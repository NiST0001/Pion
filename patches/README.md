# 固定 SDK 的宿主补丁

`pi-coding-agent-1.4.0-node-executable.patch` 对应锁定的 `@earendil-works/pi-coding-agent` 1.4.0。声明与运行时代码新增 `RpcClient.pionHostVersion = 1`、`nodeExecutable` 和 `onHostPipe(stream: Duplex)`。显式 Node 原样传给 `spawn`，默认仍为 `node`；未传回调仍使用三个管道，传回调时启用第四个管道并在记录 child、安装退出/错误监听后、RPC 读取前交付。回调抛错时 child 保留在 client，所属调用方仍须等待实际进程与全部 stdio 收口。

`node scripts/apply-sdk-patches.mjs` 解析安装的包；隔离副本可使用 `--sdk-dir <package-directory>`。脚本先核包名、版本、两文件的完整已知内容及整体状态，仅接受全部原版或全部目标版；目标版重复调用保持幂等，未知内容、版本或部分应用均拒绝。写入失败可能留下部分状态，后续调用会拒绝，需人工检查。脚本不下载、不清理用户数据；补丁文件供审阅与隔离 fixture 使用。源映射未重建。

Pion 的 `createNodeAgentRuntime` 在 client 实际启动前检查 capability、绝对路径、常规文件和访问权限，接受组合入口提供的可选 `nodeSha256` 并在启动时核对；构造和状态读取不访问文件。`selectNodeExecutable` 是纯路径选择：开发入口显式传入 `PION_NODE_EXECUTABLE`，打包入口使用 `resources/node/node.exe` 或 `resources/node/bin/node`。入口仍须接线并保证来源可信；路径及摘要检查属于启动时快照，发行布局、各平台和进程/管道真实收尾须单独验证。此补丁未授权读取或迁移凭据。

`scripts/prepare-node-runtime.mjs` 不下载、不执行构件。显式传入 `--source <绝对文件> --destination <绝对目录> --manifest <绝对文件> --version vX.Y.Z --sha256 <小写摘要> --platform <linux|darwin|win32> --arch <x64|arm64>` 才会创建 staging；目标文件和 `manifest.json` 使用排他创建。`--check` 代替 `--source`，只读校验现有 staging。manifest 是严格字段 JSON：`version`、`sha256`、`platform`、`arch`、`source`、`signature`、`license`，摘要针对解包后的可执行文件；前四项还须匹配外部显式参数。版本核对的是受控清单身份，脚本不会执行二进制探测版本；source/signature/license 字段仅记录出处，签名信任链、许可证、架构和真实版本仍是独立发行门。集成方可导入 `prepareNodeRuntime(options)` 执行相同预检，或以上述 CLI 的退出状态作为 preflight；`destination` 对应复制到 resources 的 `node` 目录。失败可能保留局部 staging，后续请求拒绝覆盖，需由负责人检查处理。
