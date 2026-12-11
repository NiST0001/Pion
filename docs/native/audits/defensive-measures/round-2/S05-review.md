# S05 二轮只读复核

- 覆盖 `src/main/agent/agent-bridge.ts:5601–7000` 全部1400行生产段；217候选全部归类，输入hash一致。边界补读5570–5600、7001–7030。整文件869命中未当作本段数量。
- 42机制、29政策组、215候选机制位置、2个类型声明ordinary。机制包含产品/身份/资源与额外政策，分类见JSON。
- **最严重 S05-013**：`mutateNativeSessionFile:5768`在停止前先置invoked；成功停止后的realpath/stat/header/ledger/偏好/回调等普通错误，在5886–5906留下双路径removal、quarantine、全局migration和backend busy/historyMutation。源FD成功close也照样。6094直接证实此门封住所有会话选择。delete同用迁移总门。
- **撤销区别**：6053–6058 finally清messageRevertInFlight/busy/historyMutation。停止失败隔离归外部helper；5992–6006 native追加尝试失败留单路径锁，是否已实际write待proof/helper核验。停止前capture账本普通失败自身总门照常清。
- **传统delete区别**：6239–6243 removal始终finally释放；账本/unlink普通失败结束本次，原生转发走上述永久migration策略。
- 其他扩大：租约尝试即消耗、YOLO纯内存动作也要求完整idle、命令准备三次state两次entries并JSON比较，compact又读全分支；多层全池启动/provider/能力准入。mode/command/model真实Promise槽成功失败都有release，分别记账。

## 来源

- main `main@2c4e063db548c7868587cecee28667823642adcc:src/main/agent/agent-bridge.ts` 已有传统delete/revert/子代理/模式的大量门；已读对应1192–1210、4550–4667、4747–4883、5094–5197完整对照区段。YOLO和部分null小分支主线未逐一核。
- `git show 9d038715`实读原生文件事务完整新增及失败保留；`git show 235e7b32`实读appendStarted新增。其他native函数由main→HEAD新增函数体证实；最初commit未全追，无LLM作者结论。
- 工作树新增仅本范围 `captureNativeSessionPreferences:6893–6936`；其guard/read/set完整读过。事务/追加锁的当前工作树段无增量。7475后setter签名增量归其他分配段。
- SDK只读安装1.4.0版本与`dist/core/session-manager.js:1150–1304`公开branch入口；可证entry存在/非空分支规则。SDK其他RPC/SettingsManager/迁移删除未核，无全SDK来源结论。

## 未读与验证

- 6项未核详JSON：段外当前Bridge门和释放、外部撤销/发布helper、其余SDK、上层入口活性、更早Git与部分主线子分支、其他Bridge分配段。分配段内无未读区间。
- 仅源码、Git、hash与JSON覆盖静态检查。无测试/构建/GUI/SDK执行/网络/认证/真实资料/任务/再委派；仅新增本轮两份输出。
