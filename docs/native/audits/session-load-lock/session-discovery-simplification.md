# 会话列表发现：普通读取与逐文件发布

## 范围

本批仅改 `src/main/agent/session-discovery.ts` 及其直接测试；既有 dirty 文件保持。列表仍为冷态只读，未调用 SDK Agent、迁移、认证、网络或写入会话源。

已阅读 `docs/feature-contracts.md` 的会话标题、项目侧栏和基础会话发现条款，以及锁定 SDK `buildSessionInfo` / `getMessageActivityTime` 的实际实现。

## 清理

- 每次扫描一次普通 `readdir`，ENOENT 直接作为本次已知空；移除缺失双读、目录前后 stat、第二轮枚举及整桶一致性拒绝。
- 每文件一次普通 `stat` 作缓存提示；变化后 `open(path, 'r')`、线性读取、实际 `close`。移除 nofollow/nonblock、多轮路径/FD/inode 证明、读取字节必须等于起始尺寸及文件变化整桶拒绝。
- 64 桶保作已结束缓存的 LRU 提示；实际 pending 多于缓存提示时正常读取其他桶，无 pending 容量硬拒。
- 单文件普通失败保留该路径上次已读元数据，健康文件继续更新；完整成功读取按实际新 header 更新。成功枚举中已消失路径退出。目录普通失败保缓存并报本次错误，stream 可先给旧已读行，最终仍抛错；没有旧值时沿普通失败收口。已有旧值仅代表先前读取事实，未增加“当前源已重新核验”的声明。
- 去每行完整 JSON.parse 和与列表无关的严格 schema / version / ID 正则校验。局部字段扫描跳过巨工具输出、图片 data 和其他无关字符串，再对实际需要的 JSON 值解码；最新完整名称、首条有效用户预览、全部 message 条目计数、用户/助手活动时钟和真实 header cwd/id 保持。消息与文本块的私有 widget / redacted 预览边界保持。
- 在本次检索范围内未发现现成字段投影 scanner；扫描器局限于该文件，无新增通用队列框架、配额、deadline 或源码签名。

每个 scan 的 Promise 继续持有实际 open/read/close。取消订阅和提前退出 stream 只退休显示消费者；实际 FS 持续结算。close 普通失败结束当次文件读取，下次显式扫描可重新打开。

## 渐进接口与顺序

```ts
SessionDiscovery.stream(cwd, { signal? }): AsyncIterable<SessionMeta>
SessionDiscovery.list(cwd, { signal? }): Promise<SessionMeta[]>
```

- 同 bucket 的 list / stream 共用当前实际 scan；真实 header cwd 精确过滤仍按每个订阅者执行，编码碰撞的不同 cwd 保分离。
- stream 每文件完成实际 close 后立即发布该行，缓存命中在路径提示读取后发布；后续慢文件继续读取。晚订阅从同次 scan 已完成的真实行开始回放，随后接收后续行。
- 渐进序采用原文件名降序扫描顺序，和最终活跃时钟顺序分开。stream 无最终重复行；消费者在同次 scan 内按真实 path/id 收集，按 `mtime` 降序显示，等迭代成功结束后提交该完整集合。相同 mtime 保原文件名顺序。失败沿调用者原错误/旧显示处理，避免将部分行误作完整空列表。
- list 保原 Promise API，完成后返回最终 `mtime` 降序；每个消费者都获得独立元数据对象。
- 单文件读取失败在当次 scan 标记信息性 `partial`。stream 先交付全部健康行与原已知行，实际扫描及 close 结束后报告本源读取不完整，供 Node catalog 沿原路径发布该分支 unavailable；list 仍返回可用行，缓存继续更新。下次显式扫描独立恢复，无新增重试、期限、配额或长期锁。可选 Token 未知及 SDK 省略字段沿原投影语义处理。
- Bridge / Node catalog 的接线及共享长期契约文档由父任务集成，本批未改其文件。

## 已执行验证

隔离临时目录回归（无真实 profile、原始资料、SDK Agent、GUI、Auth、联网或安装）：

```sh
PION_DISCOVERY_BENCH=1 ./node_modules/.bin/vitest run tests/unit/sessions/session-discovery.test.ts --reporter=dot
git diff --check -- src/main/agent/session-discovery.ts tests/unit/sessions/session-discovery.test.ts
```

最终定向回归 13 项通过，含渐进首行、晚订阅回放、提前退休 stream、共享实际扫描、慢 close、取消等待、缓存提示、普通失败恢复、cwd 碰撞、私有 widget 与元数据语义。

合成工具文本与图片 data 各 122 MiB，均排在首条可见用户文本之前；文件实际 255,853,171 字节。最后一次本机样本冷读 141.39 ms，缓存命中 0.41 ms；传给 JSON.parse 的最大选中值长度为 36。完整计数 4、末尾最新名称、真实活动时钟及预览均核对通过。临时 fixture 在测试结束清理。该结果仅对应本机合成样本，未声称真实业务窗口速度或旧版本对照。

首次运行旧定向套件时 16 项通过、13 项因待删除的目录证明、版本/schema 拒绝、变化拒绝及容量硬拒预期而变红；随后按用户本批约定调整直接回归。未声称对原实现执行了新 stream 套件的红灯验证。

未执行完整类型检查、全仓检查、构建或实际窗口验证；父任务负责集成后的集中验证。复核了 AGENTS.md，本批职责与路径未变化，共享行为条款待父集成同步。

### 局部失败提示接续

执行 `./node_modules/.bin/vitest run tests/unit/sessions/session-discovery.test.ts --reporter=dot`：18 项通过，1 项显式 benchmark 跳过。新增临时 fixture 覆盖缓存文件坏行／普通 open 失败、新文件坏行、健康行继续发布、list 返回可用行、stream 末段报错、修复后正常 EOF 与缓存刷新，以及下次枚举采用真实删除；可选 Token 未知正常 EOF 另有覆盖。本轮未运行基准、GUI、SDK Agent、认证、网络、安装或真实资料操作。
