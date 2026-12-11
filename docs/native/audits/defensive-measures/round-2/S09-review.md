# S09 第二轮只读审计

- 覆盖：16 文件/段，151 个词法候选全部归类；完整生产段已读，partial 0，未读生产范围 0。全部输入 hash 匹配。
- 机制：68 组，44 个 family；显式实现位置 175（保守下界，额外位置见各机制 notes）；候选 ordinary 6。零候选文件也补查实际守卫。
- 分类：{"extra-policy": 24, "resource": 11, "format": 6, "product-rule": 9, "identity": 9, "repeated-admission": 7, "protocol": 2}。分类只描述机制；extra-policy/repeated-admission 仍需结合产品取舍。

## 最明显的扩大
- S09-021 `src/main/agent/message-revert.ts:39`：回退前整文件格式和树预检。在SessionManager.open前抛错；范围：整个会话回退，即使坏记录在另一分支也拒绝；释放：文件恢复满足当前Pion schema后明确重试；无自动修复。
- S09-025 `src/main/agent/message-revert.ts:246`：回退no-follow/nlink/realpath/FD多重快照。同步读前/读后拒绝；finally关闭FD；确认路径使用O_RDWR+fsync；范围：单个原生回退源，硬链接及符号链接路径也拒绝；释放：源恢复相同身份；后续明确操作，无持久锁。
- S09-027 `src/main/agent/message-revert.ts:274`：预览后完整源hash与payload重复核对。再次拒绝变更；范围：预览至实际提交的原生回退；释放：重新预览并获得新proof。
- S09-029 `src/main/agent/native-task-receipts.ts:18`：任务投影错误永久锁存producer。projectionUnavailable=true；后续非null输出拒绝；失败再clearProjection；范围：该createNativeTaskReceipts producer全寿命的正面任务面板发布；释放：本闭包无清false路径；新producer/runtime。
- S09-056 `src/main/agent/subagents.ts:253`：所有兄弟写工具同一串行槽。跨全部siblings串行before父权限门+执行；失败tail消化后续仍跑；范围：本runner所有children写工具吞吐；read/grep/find/ls并行；释放：当前pending结束后下一个；挂住则后继等待。
- S09-062 `src/main/agent/task-planning.ts:224`：append抛错后按session永久禁后续任务写。unknownAppendScopes加入sessionId/path，回滚本地tasks/nextId/planId；后续CRUD一律拒绝；范围：同factory该session全部后续任务写；list/get仍可用；释放：代码无delete/clear该Set路径；提示需重新打开runtime。
- S09-068 `src/main/agent/tool-receipt-archive.ts:34`：rollback或资源close失败永久封归档。failure锁存，后续use抛同failure；close先closed=true；保database引用；范围：同archive对象所有后续has/remember/forget；上层影响未跨域证明；释放：本对象无自动恢复/重试；正常close成功清failure但closed仍拒use。

## 其他补漏

- 子会话 producer/store 各256容量、30分钟真实终态TTL、200行/64Ki字符/128Ki包、8192字段；严格包字段、root收据、revision和路径绑定。显示失败局部降级，执行继续。
- message-identities 的2048条缓存、512字符token、调用方注解剥离、widget/媒体白名单投影及反复完整branch对象核验。
- 提问8000答案/2000问题/2–8选项、5秒设置读等待与真实pending单槽；取消/无UI terminate和同题共享deadline。
- 子代理系统提示模型列表4096扫描/64项/7800字节，最近4条父用户文本/24000字符，summary/result/error/usage去重窗口预算。
- pending-requests为请求资源清理，queue filter为显示去重；未将一般map/filter/数值控制流全部计为额外政策。

## 来源

- main 固定为 `2c4e063db548c7868587cecee28667823642adcc`，当前HEAD `42742fa5de34f9124d4b4e5bb5e47ab04b3b3fb6`。main 已有机制继续登记 Pion 自加。
- message-identities/message-display-source/native-task-receipts 的新增文件历史为 `9d038715`；原生回退proof链 `235e7b32`；任务append锁存和提问owner门以 `git log -S` 读取到 `9d038715`。原有块与新增块分开记录。
- 完整读到16份分配生产文件；SDK只读安装的1.4.0 public index→SessionManager有关load/open/append/branch/reset段，未执行SDK。SDK先更新内存再持久化和允许部分加载/迁移有实源证据；Pion额外永封/整树预检仍单列。
- Git作者与具体LLM作者无对应证据，不作推断。main缺路径单独只证明缺路径，结合新增历史才记native-added。

## 未核

- S09-U01 `src/main/agent/backend-events.ts:55`：SDK1.4完整agent_end/agent_settled及content类型语义未逐段对照；当前Pion completion门和影响已读清，未证明其与SDK所有终态严格等价。
- S09-U02 `src/main/agent/subagents.ts:159`：SDK generic executionMode sequential及同文件mutation调度未完整读取；父级实际before/after hook、projectSubagentBatchResult实现与回退beforeAppend调用方未完整追踪。

合计 2 项域外/SDK完整语义未核。测试、类型检查、构建、GUI、网络、认证及真实资料验证均未执行；只新增本报告JSON/Markdown，生产与其他审计报告保持原样。
