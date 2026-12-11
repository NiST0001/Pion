# Pi 包装层的额外防御：来源与重复实现复核

## 对前一份清单的更正

用户关注的是：**Pion 相对 Pi SDK 自行增加了多少限制，为什么 GUI 包装层会积累这么多策略**。

前文“103”仅为审查分组数，混有多个策略、重复实现、正常宿主关联、旧 Pion 自加逻辑和原生新代码。它无法回答新增措施的完整数量。“统计得太宽”也只解释了一部分：分组内部压缩了许多新增拒绝、长期锁和升级分支。

**目前撤回任何完整总数。** 已有源码证据足以确认过度加层；实现分支与独立政策须分别计算，主线已有也仍可能属于 Pi 外的 Pion 自加策略。

本轮只读当前代码、Git 对象和安装依赖，新增审计文档；没有生产修改、测试、构建、GUI、认证、网络或真实资料操作。

## 1．可复核样本：16 个核心适配文件，138 处执行分支

定义：独立条件通向拒绝、持续锁存、退休或故障升级，计一个执行位置；同一 if 多条件合为一处；普通显示/取值/数学判断和测试断言排除；helper 定义及调用避免重复计数。

这是人工阅读样本，尚未穷尽这些文件，更未穷尽整个项目。**138 是样本分支数，包含正常业务及宿主协议准入，仍需逐项判断哪些属于额外政策。** 同一政策可在多个层级实施，故这个数也无法与前文103分组直接比较。

### Rust 样本

路径前缀：`native/gpui/src/`。

| 文件 | 抽样分支数 | 纳入的执行位置与行为摘要 |
|---|---:|---|
| `read_only_owner.rs` | 10 | 66连接状态；74零epoch；90Ready；91票据；104–106clipboard准入；145–146响应身份Fault；153未知拒绝票据Fault；162未知event Fault；197关闭epoch；198关闭错误Fault |
| `agent_client.rs` | 15 | 25主路径；27–28preview路径；30–31opener路径；33–34helper路径；41–45catalog路径配对；259只读helper；260epoch；292退休；293ticket；296专用导入入口；300–302导入范围；304格式；443停止解码；467–486panic后永久park；553clipboard close_unknown转连接收尾 |
| `agent_wire.rs` | 20 | 17JSON资源预算；46重复key；53payload预算；63编码预算；74decoder永久retire；79累计输入；85帧长；87批量帧数；242只读方法；680hello顺序；686accept顺序；696Ready；698票据/容量；710收包错误retire；722Ready精确值；728phase；739响应字段；741响应pending；742–744显示结果预算；750sequence gap |
| `backend_chat.rs` | 10 | 307target；312epoch；620同path身份；635–636选择来源；678–680重复query；697Status在途；702Sessions在途；1345–1346发送资格；1348slash路径；1349–1350空输入 |
| `backend_chat/queue_edit.rs` | 7 | 51–52回执来源；53精确字段数；60–61未知phase/error推不可重试；80–82综合edit门；84–86run fence；165–166持久unknown；167–169永久retryable=false |
| `backend_drafts.rs` | 10 | 286–295rewind vacancy；313–318恢复资格；333status采用guard；346–350精确unknown回执；368–371恢复前再查；385–387再次锁unknown；443–445ACK完整相等；482–484删除资格；629–630选择修订；735–736同步save失败锁journal |
| `backend_workspace/workbench_navigation.rs` | 5 | 87–93组合导航门；152缓存稿拒绝effect；156–157destination再查；223导航永久retired；266Take采用再比原稿receipt |
| `system/file_picker.rs` | 3 | 50–52closing/busy；106–108关闭后退出普通poll；159已Ready Unknown仍关闭失败并保请求 |
| **小计** | **80** | 这些被抽样的执行分支在HEAD已存在；当前新hint校验另未计入 |

### Node 样本

路径前缀：`src/host/`。

| 文件 | 抽样分支数 | 纳入的执行位置与行为摘要 |
|---|---:|---|
| `agent-pipe.ts` | 11 | 96握手期限；151–154预算retire；191–192输出tail失败retire；236–240旧history失败；272–278拥塞降级；293序号耗尽；352domain0事件retire；360输入chunk；407–408request顺序；410–417stopping/只读；420–422并发阈值 |
| `agent-service.ts` | 0 | 样本读了装配/guard调用链，避免再数下列helper调用 |
| `native/business/registry.ts` | 8 | 34–39目录合法；93–94未注册；97–98lane形状；100lane忙；101高水位；104–114context锁stale；130–133完成后发布失败；151–152聚合shutdown失败 |
| `native/business/session-source.ts` | 12 | 76–84源资格；90–96选择租约；127–131动作参数；133–135选择修订；141–143重复invoke；158–160destination guard；179–189发布文件再证明；236unknown锁源；251–258effect.take；266–281taking锁；285–287ACK；303unknown阻shutdown |
| `native/business/worktree-helper.ts` | 9 | 45–50quarantine；65–68root形状；78/112scope/argv；128–130自定义filter；144–145输出；152–163runner失败永久等待；178–187仓库再验；220–234rename资格；272–274结束仍持资源永久等待 |
| `native/business/git-source.ts` | 8 | 99–105argv白名单；129–130输出；145–153runner失败/缺receipt永久pending；176–187registry结构；232–233close失败隔离；236–238rooted路径；364–369快照再验；609–613写前再次capture |
| `native/conversation/conversation.ts` | 6 | 167–170选择修订；144–148/310/357发送前后信任；151–160state身份；294–295/472/518连接busy门；321–323mode；363–370模型资格 |
| `native/conversation/queue.ts` | 4 | 99–101canonical路径；102/67owner选择；103queue单槽；69–84/104–105unresolvedEdit阻后续队列 |
| **小计** | **58** | 当前源码口径；包括本轮已缩小的局部失败路径 |

以上16个路径在当前main中均无同名文件，只能直接证明它们是原生适配实现。每项合理性仍需 SDK 对照；路径不存在不证明对应语义在旧前端或SDK完全不存在。

## 2．三种来源均已证实

核对基线：main `2c4e063db548c7868587cecee28667823642adcc`；merge-base `55857cb0df67295151560bed70db53f6b3b91b20`；HEAD `42742fa5de34f9124d4b4e5bb5e47ab04b3b3fb6`，另核当前未提交diff。

| 额外政策 | 来源事实 |
|---|---|
| 共享全局历史操作门、历史writer失败后路径隔离 | main/base已经有；可核到 `22230502`（2026-09-12，消息撤销功能） |
| 能力控制失败隔离backend/cwd/path | main/base已经有，核心quarantine正文相同；可核到 `170ef92a`（2026-10-24，能力开关） |
| 全局sessionMigrationInFlight | main/base已有原始门，可核到 `323d771d`（2026-10-12，会话管理）；原生新增写入者并扩大错误保留 |
| Native迁移普通后置错误保全局门、未知文件集合、Git全后台空闲及全局lease | 原生分支新增，可核到 `9d038715`（2026-11-11） |
| RunStore普通序列化/写入失败锁failed | main/base无此锁，原生分支 `9d038715` 新增；当前与HEAD同语义 |
| guardian panic后永久park | `9d038715` 已存在，本轮未新增 |
| queue edit恢复错误永久retryable=false | 可核到 `235e7b32`（2026-11-24），本轮未新增 |
| 发送后模型偏好、About/diagnostics等新增租约/SDK元数据核验，及hint严格schema | 当前未提交增量仍有新的校验入口，需继续审查其职责与失败传播 |

main已有的策略仍是Pion包装代码的一部分。另一方面，当前main删掉了一些原本在merge-base已存在的ComputerUse功能，该家族的来源须追到共同历史。

Git author记录只有提交身份，这些大提交常为跨功能checkpoint；它无法可靠证明具体哪次模型／用户编写某一分支。当前未提交内容同样缺完整会话级来源记录。可以确认代码和来源阶段，无法诚实报出“当前这个模型亲自写了多少”的精确总数。

## 3．与实际 Pi SDK 1.4.0 的对照

实际读取安装依赖的公开入口，未执行SDK。

| SDK已有职责 | Pion在外面增加的业务处理 |
|---|---|
| `pi-coding-agent/dist/modes/rpc/rpc-client.js:449–503` 负责请求映射、超时/负响应reject | `src/main/agent/agent-bridge.ts:1033–1063` 对已调用且非认可负回执的错误再推quarantine；`:1003–1010` 扩到cwd/path |
| `dist/core/agent-session.js:1631–1694,1778–1810` 负责prompt/streaming/steer/followUp/压缩资格 | Bridge再建localFollowUps、dispatch lease、busy、额外State读取和FIFO调度；可编辑队列功能与SDK已有忙闲处理混在一起 |
| `dist/core/agent-session.js:1971–1987` abort相关运行并waitForIdle | Native conversation先读State，Bridge再querySessionInfo核身份，才调用abort；读取失败可挡本次Stop |
| `dist/core/agent-session.js:2008–2024,2115` 起负责setModel认证、记录、thinking clamp | Bridge外包窗口/frame/client/live/capability/trust租约、额外State核验及Pion偏好保存 |
| `dist/core/agent-session-runtime.js:102–173` 负责switch/new、旧会话清理及runtime替换 | Pion再判空复用、后台重组、quarantine和多层选择/接管资格 |
| `dist/core/session-manager.js:1374–1413` forkFrom负责读源/头、新ID/parent和写副本 | `src/main/agent/session-publication.ts:71–85,115–195` 再建nofollow、stamp、全文/hash、目录sync和close证明事务 |
| `dist/core/agent-session.js:3541–3553`、`dist/core/export-html/index.js:165–198` 提供HTML导出 | Pion再加idle/队列门、scratch发布、前后读取及文件unknown锁 |

迁移删源、多后台、可编辑队列、用量账本确属Pion额外功能，相关实现有实际需求；把这些功能的失败变成全局长期锁，是另外一层自行添加的政策。宿主私有管道、线程与GPU生命周期也有适配需求；永久park、普通错误冻结业务是宿主选择的失败策略。

上述SDK对照限已读入口，未声称整个依赖包没有其他实现。

## 4．为什么数量会膨胀

从代码能直接看到四个累积方向：

1. **重复建业务状态机。** Rust UI、Node适配、Bridge、SDK各自掌握ready/busy/selection/queue等状态；同动作每过一层再判一次资格。
2. **错误分类保守且扩散。** 未认可的错误或缺自定义回执，常被推为unknown，再转成永久锁、禁止恢复、保进程或整连接退出；范围还会从一操作扩大到source/cwd/全部backend。
3. **把显示接管做成多阶段事务。** capture/reserve/invoke/commit/take/adopt/ACK各加凭证和前后重查；跨阶段又设置额外pending和失败恢复资格。
4. **共享总门把附加功能变成基础聊天前置。** 账本写入、迁移、导出、Git、能力替换等失败能影响普通发送；包装层获得了超出薄GUI映射的控制权。

例：queue.send在Node侧已经过pipe状态/容量、queue来源/单槽/unknown、捕获选择、dispatch前重查、conversation再次检查、Bridge session operation及回调guard；Rust和SDK还各有自己的准入。这些逐层检查的累积比103个名称所表达的复杂得多。

本轮应确认的是：**实现已偏离薄GUI包装边界。** 目前尚无完整去重的新增政策总数；138样本只说明已核实现位置，103分组只作索引，全仓总量另待核定。后续统计必须保留“SDK已有/Pion新增”“政策/实现位置”“历史/本轮”“正常归属/额外阻断”四个维度。
