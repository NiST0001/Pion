# 历史基线延迟比较

## 源码调整

- `src/host/native/conversation/history-reader.ts`：无匹配、已写出的 base 时，Full 直接投影和装页；Context 后的 Full 续包同样省去整分支原文 JSON/SHA 扫描。
- 最末块实际 write 成功仍由原 `HistoryPublication.publishedLast()` 提交基线。基线保留当次实际私有 `Snapshot`，待后续请求真正携带匹配 base 时，再计算旧／新快照的指纹并复用已有派生缓存。
- 同一私有 Snapshot 对象在 mode 相同且旧 publication 仍有效时复用完整前缀，来源于既有 immutableEntries SDK 接缝或文件快照缓存；选择图片权限退休、text／selected／selected-helper 切换均重新完整投影。上下文替换产生新 Snapshot 并比较原内容依赖；自定义可变来源继续沿原 structuredClone 隔离。
- 新快照仍完整比较原正文、轮末时间、工具依赖及媒体上下文，沿原最近 user 轮次回退。没有按长度／时间推断全等，未改正文、索引、SDK ID 或工具输出。
- 失去选择、最终 write 丢失、旧 guard 失效及投影损失仍沿原 publication 门；无自动重发。

## 回归与验证

- `tests/unit/host/native/native-history-transfer.test.ts` 增加首次 Full／所有续包零原文指纹扫描、约 1.8 MB 工具结果完整、下一次真实内容变更回退，以及同一 immutable Snapshot 零指纹复用用例。
- 静态 `git diff --check` 通过。
- `native-history-reader.test.ts -t 'ordinary Node source'`：3 项通过，其余跳过。
- 接续排查：旧执行在 Vitest RUN 后无 testbody 输出的现象本次未复现。保留原 namespace spy 与 named imports 后，1.8 MB 新用例单跑通过（用例 19 ms，import 1.83 s，总计 1.93 s），原 42 项 Transfer 全文件通过（总计 2.30 s）。这些收据排除当前快照中持续发生的 import 循环、spy 初始化挂起或 Full loop 死锁；此前超时的具体根因仍缺现场证据，未推断为生产故障，也未添加超时或 fallback。
- 删除临时 baseline debug 输出，补充同一 immutable Snapshot 的 mode 切换、已退休图片权限及共享实体／替换隐私上下文回归。Transfer 全文件 44 项通过（总计 2.15 s）。
- 最终 Reader＋Transfer 集中执行：2 文件、120 项通过（总计 12.28 s）；含真实正文变更、轮末时间／tombstone、工具依赖及私有 sibling、末块 write 成功／失败门、换选与 contiguous stream 回归。未延长 timer，保留原约 1.8 MB 数据，未删用例。
- 未执行真实资料、Agent、Auth、网络、GUI、安装或提交。

## 生命周期变化

已写出基线现在保留一份实际私有快照，直至下个完成基线替代、换选或 reader 退休。该引用替代首包前预计算指纹；没有后台任务、额外队列或新限制。
