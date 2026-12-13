# 跨层清理与隔离验证

基线 `39fe3978` 后的工作树。沿用[原 103 组](cleanup-status.md)的授权边界，以下列本轮追加实现。工作树另有界面、渲染和依赖变化，文件总数仅作快照参考。

## 实现与保留规则

| 路径 | 清理结果 | 保留依据 |
|---|---|---|
| `src/shared/desktop-protocol/{handshake,agent,native-business}.ts`、`src/host/{agent-pipe,agent-service}.ts` | 物理帧解析和逻辑文档分开；已解析参数直接交服务，各域按操作校验字段；可定位的参数错误仅结束该请求 | 重复键、非法票据、实际目标与选择、读写权限、原连接及真实 pending |
| `src/shared/json-string.ts`、`src/host/{frame-codec,policy-pipe}.ts`、`native/gpui/src/{agent_wire,text_transport}.rs` | 按 JSON 转义、UTF-8 和真实信封装帧；普通请求直接编码，长正文上传凭证绑定原参数，一次使用。FD3 分片后等实际末段写回 | G1 物理 1 MiB、四字节长度、Unicode 标量、顺序与原 ticket；权限 pipe 和执行回执保持 |
| `src/host/native/conversation/history-{reader,encoding,transfer,user-images,file-changes}.ts`、`native/gpui/src/backend_chat/history_live.rs` | 上下文、索引、完整正文沿同一冻结来源；超大地标单项分片，后页独立装满；图片槽与文件改动随所属行，实时证据跨页接续 | 隐私与工具关联、原分支、时间、可见来源；末块实际写回后复用基线。滚动和跳转继续读本地索引 |
| `src/main/agent/{live-session-state,message-identities,session-token-total,backend-events}.ts` | 长身份原样比对；冲突证据随 producer，移除 64／4096 次失忆窗口。原生 STATE 省去普通工具参数遍历、结果与图片重解码。Bridge 实时投影跳过工具调用参数和图片数据；通用树沿节点／深度／字节预算，原 4096 容器与 512 键长门退出。原生工具标识原样保留，实际丢失时标记 toolCalls，正文、思考与工具分开。流式合并按正文计字节；原生用户 append 共用当前轮缓存；子代理按真实索引保状态 | 当前轮显示缓存、显示树节点／深度与字节预算、私有字段过滤保留；历史分支单独完整传输。完成按真实 `agent_settled`，Token 区分未知、零和去重来源 |
| `src/main/projects.ts`、`src/host/native/business/destinations.ts`、`src/host/agent-service.ts` | 目标列表从逐项目复制、复扫全表改为按次捕获。打开已登记目录省去全库 Git 扫描，分支查到即止；冲突读写沿同份登记 | 排队变更、实际缓存替换和 owner 退休仍使快照失效；真实 Git 分支、冲突及写权限照旧 |
| `src/main/run-store.ts`、`src/main/agent/agent-bridge.ts` | 独立用量按路径／entry ID 全量去重，一趟选对应派发，退出 2048 项淘汰和时间排序。读失败清本次残留，激活只复制同 cwd、同路径的排队项，同一 ID 只绑定一次，等值跳过写入 | 保原子写入和旧重播下界；历史已丢弃的 ID 无法重建。运行统计与使用总览独立 |
| `src/main/git/branch-delete.ts`、`src/main/agent/agent-bridge.ts` | 移除仅写入的后台预留表和不变目录数组比较。两步 Git 操作沿原租约；成功移除后跳过已消失目录的 realpath，仍查实际占用。停止报错且原进程及 stdio 确认结束后，等原权限管道再释放实例并报告本次错误 | 保目标后台集合、窗口／运行／信任／权限、在途、非强制命令、部分成功及迟到关闭归属 |
| `src/main/agent/{constants,backend-pool,agent-bridge}.ts` | 移除仅测试调用的十项淘汰函数、线性排序表、空参数及计数 getter；后端启动按 key 合并 | 原启动前和真正创建前的关闭检查、cwd 在途、真实 stop、导出和控制请求继续归所属 owner |
| `src/main/agent/capability-state.ts` | 移除长期替换 RPC 解码器及仅测试取用的错误表。原生思考 setter 只补 SDK 1.10.0 丢弃的否定响应，发出请求即还原 send | 保 SDK 请求 ID、解码与超时。模拟 stdin 同时发送 export 验证互相独立 |
| `src/main/process-exit.ts`、`src/main/agent/agent-bridge.ts` | 原 child 身份、stop、exit 和 stdio 由共享函数判定。退出确认后在一个位置释放后台及所属映射，去重复清理、弱集合与删除前第二套空句柄判断 | 换句柄保未知；已闭的 SDK 报错也等权限管道和在途 RPC，报告原错误。独立后台可单独收尾 |
| `src/main/agent/agent-bridge.ts` | 普通 stop 确认结束时同时释放等待 Promise 与关闭标志。等待撤销退出时，复用失败沿原状态对象，省去重复发布 | 关闭未知保原 Promise，永久退休继续拒新请求。迟到回执核原选择、路径、client 和状态；旧发送及撤销均无自动重放 |
| `src/main/agent/agent-bridge/session-source.ts` | 迁移只解析首行，头与原始正文视图分段写入，省去按行拆分、重复拼接及兼容分支的第二次全文读取 | 原生迁移沿原 FD、硬链接、完整字节与戳核验。重名／换选保源，已停后台独立释放。A08、C14 普通统计失败作提示 |
| `src/main/agent/{ask-user,message-identities}.ts` | 提问回答按原 trim 返回完整内容；工具显示回执从 2048 项滚动缓存改为随 SDK 同步通知持有，返回／抛错即释放 | 取消与期限、原 SDK 对象、分支和订阅。SDK 1.10.0 `core/agent-session.js:721,2940` 同步派发 |
| `src/main/agent/{agent-bridge,desktop-commands,session-publication}.ts` | 分叉、撤销、任务及模式沿已有 SDK 的窄查询或分支；复制与分叉在源目录打开独立 writer，提取草稿后再创建子会话。原生撤销预览验证源树，提交复核字节指纹与 SDK 身份，写后同步并核原前缀和单条新增标记 | `createBranchedSession` 修改接收者；缓存 reader 保持原分支。已创建、同步／关闭、账本与界面采用分别记录，保原选择、leaf 和无覆盖发布 |
| `src/host/native/{business,conversation,media}/` | 草稿、媒体、排队取回和预览按实际目标占槽；派发前只核所选项、交接时按原顺序取源。PNG 私有数据复用、等尺寸省缩放；共享 helper 仅串行实际使用 | 草稿版本、IME、同一请求归属、原字节与派生预览隔离、真实文件事务和进程退出；失败零自动重发 |
| `src/host/native/business/{models,preferences,git,commands}.ts` | 冷目录和已有 runtime 复用同次来源；模型刷新先核游标，只生成所需页。更新日志按完整响应装页；显示补丁由 Store 解析。Git 图与变化提示独立于审查；只读命令省去无关写入等待 | 原有 provider 可见性、模型与子代理授权、认证归属、命令确认、Git 快照与手动冲突凭证 |
| `src/main/agent/{agent-bridge,mcp-status-bridge,slash-command-files}.ts` | 旧队列的候选、续接和激活恢复只看所属 run 派发／启动／工具记录，省去逐项打开整段会话并猜同文消息。MCP 复用后端持有的退休 ID 集合，移除八次截尾及每帧复制。移除命令文件未使用的 Infinity 和旧错误导出 | 保真实派发和未发项、零自动重发；后端退休释放状态，旧实例结果持续失效；原命令文件事务保留 |
| `src/main/agent/{runtime-host,mcp-status-observer,agent-bridge}.ts`、`src/shared/mcp.ts`、`src/host/agent-service.ts` | 清掉状态观察从未读取的 busy 对象和闲置 2 秒常量，权限及提问回包省去失效的交互特例参数 | 新旧采样沿原周期和 runtime 归属；MCP 启停、工具执行租约、实际回包 owner 及关闭检查保留 |
| `src/main/{terminal-service,command-runner,verification,plugin-manager}.ts`、`src/host/native/business/terminal.ts` | 终端在 realpath 前登记打开，解析后只占用相关工作树；按 flush 序号读完整后缀，游标冻结同批结果，末页按 null 游标实算。移除例行命令期限、目录字节／项数、验证列表二次裁剪。插件 CLI 省去每次启动对指定 Node 的同步 stat/access，沿 execFile 获取实际结果 | 固定 Node 路径与 HOME、CLI callback 和 close、原 cwd、实际 onExit、已退出终端缓存、显式取消与期限、验证保留记录及标明截断的输出尾部、插件来源和操作意图 |
| `native/gpui-linux/src/linux/wayland/clipboard/`、`native/gpui/src/background_video.rs` | 剪贴板读取由 offer 退休唤醒；视频按真实尺寸计算，逐段扫描时间戳，未知收尾保原进程资源 | FD、URI、来源、checked 计算和背压。`renderer.rs`、`ui_material.rs` 的硬件夹具等待只属 GPU 测试 |

未改 deny／ask、Plan、defaultTools／ceiling、信任、父子继承及逐次 codemode 费用审批。`runtime-host.ts` 两处 15 秒信号与本机 SDK 1.10.0 `dist/main.js:677,736–738` 一致。生图请求和参考图合同、真实编解码及设备 ABI 继续执行。旧 `projectHistoryPage` 分页、当前轮显示缓存及验证输出尾部各有独立用途。

## 验证范围

以下各批使用独立临时 HOME、Pi、XDG、Pion 与 TMPDIR；复用离线依赖。下表按各层最后一次集中批次列示；Rust 批次早于后续 Node 专项修改，未重跑窗口。日志位于本机临时目录 `pion-cleanup-follow.0lQPxS2o`，无随库发布。

| 日志 | 结果 |
|---|---|
| `focus45` | 提问、身份、轮末及终端 9 文件 144 项通过，含 realpath 重入关闭、别名与无关目录、超长回答及同轮 2049 条消息 |
| `focus46`、`rev47` | 目标列表、注册与后端等 8 文件 118 项；撤销定向 29 项。旧 `rev46` 将无关后端启动当成撤销冲突，核对基线后分测宿主关闭、目标忙碌与无关启动 |
| `focus50`、`focus51` | 插件、权限、业务服务与 MCP 10 文件 214 项通过；另选中 1 项 SDK 内存配置重复绑定回归通过，34 项未选，无服务器连接 |
| `focus52`、`spec52` | 5 文件 117 项通过；另选中 8 项队列及恢复回归通过，237 项未选。含同文消息分开恢复、未打开历史、旧 MCP 通知跨十次替换仍失效 |
| `focus53–56` | 先暴露旧附件数／格式、子会话 ID、路径隔离、自动复扫与全后台空闲预期。按实际契约改验完整取回、精确所属、下一事件重读、目标占用和嵌套租约。停止报错夹具补真实 exit/close 及权限通道等待；模拟目录已移除、第二步可执行及新冲突保部分成功。最后 21 文件 558 项通过 |
| `type56`、`nodebuild56` | Node 和测试两个 tsconfig 通过；开发与生产 Node 构件分别通过。构件中无旧全局计数、队列猜测和 Git 预留表 |
| `node57`、`spec57` | 上一轮隔离选择：133 文件 2715 项通过；另按名称选 8 文件 62 项通过、245 项未选。Git 变更使用模拟命令，未执行真实工作树操作。各轮有重合，分开计数 |
| `focus58–60`、`type60` | 旧模型夹具及换 child 过早释放复现后修复。最终 17 文件 661 项和两套类型检查通过 |
| `migration61`、`focus62`、`type62` | 首次 47 通过、2 失败，分别复现目标重名和退出时换选后残留旧后端。修复后 20 文件 707 项及两套类型检查通过。含隔离 SDK 文件、POSIX 硬链接、真实文件句柄关闭故障注入、模拟进程和 SDK 回包 |
| `node63`、`spec63` | 141 文件 2918 项通过；另按名称选 8 文件 62 项通过、245 项未选。各轮覆盖有交集 |
| `nodebuild64` | 上次临时命令引号错误，构建前退出；修正后开发 235、生产 246 个模块均通过。两套 main 产物含当次思考适配、进程身份判断与分段迁移，未命中旧拒绝表、全局计数、淘汰函数和直接 Electron IPC／导入 |
| `stop65`、`rev66` | 两种确认关闭后启动均被旧标志拒绝；修正后启动通过，104 项通过、1 项暴露再次发送覆盖原退出提示，迟到回执未恢复 ready |
| `rev67`、`type67` | 6 文件 157 项及两套类型检查通过。含普通停启、关闭未知、永久退休、撤销中换选、迟到收口、旧输入与原生迁移全过程 |
| `node68`、`spec68`、`nodebuild68` | 隔离回归 142 文件 3022 项通过（撤销文件全选）；另 7 文件按名称选 32 项通过、174 项未选。开发 235、生产 246 模块；两套 main 产物抽查同上。无真实业务窗口验收 |
| `node48` | 上述插件／MCP 收尾前，117 文件，2212 项通过；覆盖会话、权限、模拟认证与图片服务、账本、业务域、传输和终端等 |
| `spec48` | 6 文件，51 项按名称选中通过，209 项未选；含分叉／复制／撤销、完成、模拟 Git、MCP 投影、能力上限与明确期限 |
| `lib42`、`bin42`、`peer42` | GPUI lib 216 项、bin 148 项通过；lib 默认忽略的 stdio owner 单独启用，1 项通过 |
| `pipeline42`、`build42` | 7 项合成历史跨进程测试通过；GPUI 默认开发目标 `--offline --locked` 构建通过 |

- `node57` 列表合成输入 255,853,213 B，首读 111.88 ms，缓存命中 0.33 ms。`node63` 同一合成规模首读 290.38 ms、命中 0.28 ms，`node68` 首读 130.08 ms、命中 0.30 ms；并行负载及缓存条件未控制，保留两次样本。另一路 3.6 万条合成历史通过 stdio、G1 和 Rust 后台，272,327,630 B／1529 帧，Context 351.50 ms、索引 399.71 ms、完整正文 2617.77 ms。各项均为单次采样，终点分别为元数据与后台接收；实窗显示另验。
- `linux14` 仅临时隔离副本的 3 项 Composer offer 回归；完整依赖测试仍缺离线 `futures-concurrency`。本轮未开 GUI、调用真实提供商、认证、安装依赖或发布。
- 早期 SDK 分叉夹具曾在默认 Pi 目录产生两个测试副本（427 B、999 B），已告知用户并保留待确认；后续使用显式源目录及隔离环境。注入的目录同步及关闭失败按实际创建事实验证。
- 本页只记录实现与上述验证；原清单的当前源码覆盖率、政策去重及剩余范围另见[普查对账](coverage-reconciliation.md)。
