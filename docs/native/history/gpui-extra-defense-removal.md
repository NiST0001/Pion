# GPUI 额外防御移除：完整103组接续

本页记录原 103 组。后续会话、协议、媒体、业务及权限定向验证见[跨层清理接续](../audits/defensive-measures/cross-layer-cleanup.md)。

## 范围与源码结果

用户要求清理原A–F全部103个审查分组；103为审查组织口径，组内可含多项政策。ComputerUse活源完全退出，无`optionalCuaMCP`替代。当前逐行删除／保留依据见[实账](../audits/defensive-measures/cleanup-status.md)，原[清单](../gpui-defensive-measures-inventory.md)与早期报告保持原快照。原35/44/3状态统计及早期跨文件交接已由后续实现替代。文档静态复核发现的C02权限说明解析裁剪也已移除，并将原截断测试改为核完整说明；全部103组沿当前源码收口。

- 普通已返回错误只结束当次，去backend/path/capability/export/queue/Store/helper长期锁和人为never；坏JSON保源，明确读／保存可重试。真实未settle的Promise/Child/FD/GPU/picker Future仍由原owner收口，零自动重发。
- Stop直接captured client，省State/sessionInfo前读；可选backend ID、cached SDK ID与真实historyStop pending保持。process-exit等原child exit、全部stdio与writer RPC，5秒仅结束UI等待；普通已闭错误释放所属backend。
- conversation/queue按selection/run，媒体旧source分持retired ticket；BackendCommands与Workspace的BTreeMap按根ticket保存intent、callback和显示资格，Copy后续wire ticket仍归原根。读／Copy／其他target独立，同target rename/export/compact writer保持。去commands.pending广域门和editor额外freeze，内容采用继续核完整稿、CAS、IME、Entity/revision。
- G1物理1MiB、四字节长度和原身份／序列保留；累计输出、请求数、字段、nodes/depth小门退出。长逻辑response/event按真实JSON转义后字节chunk，逐块等原write callback，终块written才准history baseline复用。Cargo serde_json unbounded_depth与guardian两类chunk中间静默分支接齐。大文本request沿既有textTransfer，其他request沿原方法。
- 媒体Store／协议／持久化／UI／clipboard／history全链去32项／8组、单份／组合、96KiB及512接收门，512只作缩略生成目标。ImageReader no_limits沿现有codec；JPEG helper去RLIMIT／host kill／stderr即失败，保BE-u32、真实child/stdio/input callbacks。SVG去文件／栅格／节点／动画额度，原SMIL数值／translate/scale/rotate实现保持，未适配动画静态回落。
- display去12MiB/64KiB及多轮nofollow/stamp，普通完整readFile和原文CAS保留；参考图普通realpath/O_RDONLY/实际FD读取，用户指定生图参数与输入／输出合同保持。remote沿普通HTTP(S)/redirect/content coding与真实socket收口，去公网DNS pin及额外拒门。
- 图形去1GiB图像、16MiB atlas、32MiB缓存及256MiB instances软件门；实际占用checked核算，设备limits决定真实能力。256描述符／8字mask／三source/crop、80B LensInput／32B去重是实际host/shader布局。Screen/Frost/涂层、层序、锐利文字与原输入保持。env非法flag回默认，F12滑杆刻度与存储数学域分开，背景隐藏／失焦额外冻结退出。
- Git目标写去全仓前读：stage/unstage/selection/discard核实际目标／patch／内容，commit核HEAD/index；无关unstaged退出前置。branch/worktree删除直接非force Git，去merged/ignored-clean/唯一登记业务拒门，保实际结果、mutation lane及部分成功事实。
- 冷目录仅读真实SDK公开metadata、零认证/runtime启动；运行入口去精确SDKhash/version/patch预验。cache失效只旁路，安装／迁移去重复证明与普通失败poison；原新target/no-replace/wx自身inode和真实IO保持。正式candidate/许可证/发布审查原样。
- 模型工具的deny/ask/allow、YOLO仍核deny、plan builtin白名单、defaultTools/ceiling、trust、父子工具继承、逐次codemode费用授权和第四权限pipe保留。固定120秒/30秒确认、普通SDK提示／认证默认10分钟、8calls/5分钟codemode host门退出；timeoutAt=null表示无host deadline。用户明确maxParallel/maxTurns/maxResultChars/timeoutMinutes照常执行，正安全整数与Node真实timer35791分钟保持，300分钟产品门退出。

## 验证归属

本页只阅读源码、报告与静态diff，未运行构建／测试。最终限定收据集中在[complete-validation.md](../audits/defensive-measures/complete-validation.md)：大9.1MB Context→Index→Full fixture已真实闭环；最终wire43项通过，含Node stdio-only fixture；当前Node／测试类型检查、19文件306项Node与94项Rust定向回归、Node开发／生产构件及默认Rust开发构件均已通过，准确范围和日志列于该页。

早批[cleanup-final-validation.md](../audits/defensive-measures/cleanup-final-validation.md)的675项、权限236项和构件只覆盖当时快照；后续report中的曾失败编译／未运行测试保原事实，已由最终联动接齐源码。大历史早期仅RUN超时包含45–82秒import和fixture清理风险，最终实际tests约1.2秒，现有证据未指向生产chunk死锁。

真实GUI、SDK/Auth、网络、用户资料、费用、OS/平台、安装发行及迁移G4–G7继续独立验收；源码清理完成未代签这些事项。
