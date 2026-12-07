# GPUI 原生普通失败与重试收敛

## 用户决定与范围

用户根据「继续会话的结果未知 · 草稿已保留」明确要求移除原生适配层额外安全措施，并检查同类阻断。本轮沿前一工作区目标继续，保留已有未提交成果。

普通已结算失败按原业务服务处理；真实在途、原权限／项目信任、连接及目标归属、底层 FD／子进程收尾仍走原 owner。后续新增业务阻断先向用户说明并取得确认。源码清理覆盖会话打开／发送／停止／草稿切换，以及日常 Git、插件、整理和阅读保存，独立 ComputerUse、生图、认证与发行边界保持原范围。

## 已移除

| 位置 | 原额外限制 | 当前行为 |
| --- | --- | --- |
| Node conversation + Bridge prepare | 恢复调用一旦进入就把所有异常归为 resume-unknown；重复路径、历史叶子和显示快照预检 | 复用原会话选择／SDK 打开和启动，返回当次失败分类；旧 expectedLeafId 仅保 wire 兼容 |
| Node conversation | quarantined 后端集合、startUnknown，以及已准备但未使用的新稿阻止目录切换 | 已收口普通失败可显式再操作；未用准备沿原 discard 收尾，实际 mutation 槽保持 |
| Rust BackendChat | resume_unknown_paths、stop_unknown 和 stop_unknown_paths 按路径长期禁用 | 匹配回执结算本次请求，失败保提示，后续明确打开／停止可再次执行 |
| Rust Admission／draft start | 未确认发送保留额外 attempt 锁和编辑冻结；启动失败长期挡发送 | 响应归还请求槽，保全文、图片、引用和未确认提示；零自动重发，原 Bridge 持实际运行 |
| catalog 与 Git Switch | 空稿、原稿快照一致、journal 首次登记、源会话必须空闲等前置 | 原编辑 Entity 和媒体沿路由停驻，后台运行保持；真实选择事务和 IME 沿原门 |
| 会话整理 | 任意 RPC 错误触发面板级 mutation_unknown，并影响 clone | 普通错误只结束当次，原前置拒绝原因保留；partial／资源事实由原服务报告 |
| worktree 删除 | 原终端／验证在 helper 启动前拒绝，却因缺 helper 收据隔离整个 Git 源 | helper 前拒绝直接返回原错误；真实 helper／FD 仍等原实际收尾 |
| 提交图 | 每页前后扫描工作区 dirty／ignored 状态，并与审查来源互相失效 | 直接沿原图 revision／HEAD／refs／游标读取；普通文件变化保图与阅读位置，图回包保审查 |
| 插件 CLI | callback 和 child close 均完成的普通失败，仍长期禁用所有变更 | 保本次失败，可明确刷新并重新确认；实际 SDK pending／关闭未知仍保原 operation |
| 阅读保存 | 一次已返回的保存错误或 ACK 失配将成功初读永久改为 Failed | 只记当次失败，下一次真实滚动可保存；初读故障、真实在途及 Store 坏源保护保持 |

相应 UI 显示当次失败及可重试状态；未确认发送继续提醒核对历史。原稿仅随精确接受回执清理，无自动重发、自动授权或假定成功。复制／分叉向目标编辑器预填时继续保已有用户内容，Git 写入继续沿原审查和明确确认。

## 验证

收据目录：`/tmp/pion-native-retry.qzSqsD/`。

- `types.log`：Node 和测试 tsconfig 检查通过。
- `node.log`：14 个定向文件，303 项通过；覆盖 conversation／prepare／命令、draft／reading、Git／worktree、sessions／effects、plugins 和队列。
- `rust.log`：GPUI library 292、bin 520，合计 812 通过，9 项原显式环境用例 ignored。
- `round1/` 保首次类型 fixture 与旧 session-effect 12k 测试失败。测试已按现有 segmented text 生产路径修正为完整长文保留及 NUL 前置拒绝，生产文本限制沿原实现。
- `build.log`：`npm run build` 完成 Release GPUI 与 Node 六入口／共享 ESM；`build-debug.log`：offline／locked 开发二进制通过。仅余原 `registered_session` dead-code warning。
- `git diff --check`：通过。Rust 验证 owner `1734876`、最终类型／Node owner `1743252`、构件 owner `1748928` 均正常完成退出；原断言与失败日志保所属快照。
- 最终 debug SHA-256：`da947b7e7714163283f0ebeb3b8f168d6fc5c49e0db36e94f2d972e7903e62c2`；release：`3ead6fcbcf11dae919e818b3c5959104c6c3b9bb5b22c170e348eb8f8c3bce2b`。路径沿 `$HOME/.cache/pion/gpui-migration/rust/target/{debug,release}/pion-native-dev`。

旧 `resume-unknown`／`backend-quarantined` 错误码仅留协议兼容及诊断显示映射，当前会话适配层已移除其锁存集合与普通失败派发路径，旧码也无长期准入作用。

验证只使用离线依赖、隔离 fixture 和 headless。实际用户会话打开、真实 Git 操作、插件安装及桌面输入留待用户明确操作；本轮无业务窗口重启、用户资料写入、应用认证或业务模型请求、安装、推送或发布。色散／帧率优化继续暂停；原完整 R/W、依赖、账本、平台及 G4–G7 门保持。
