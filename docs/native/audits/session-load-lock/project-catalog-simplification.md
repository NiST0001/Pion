# 项目目录并行与额外门清理

## 源码范围

仅修改 `src/host/native/conversation/project-catalog.ts` 及直接 Node 测试。

- 首批项目标题仍按登记顺序发送，首批发布前保持 Git／会话发现休眠。
- 各项目 Git 元数据同时准备；同项目各工作树的会话源同时准备。已就绪来源公平交替，慢 Git、慢桶和大热桶均保留其他来源的发布机会。每个工作树先发布父行，再发布自身会话。
- 目录仅读既有 Git／发现来源。退出路径 4096 字符、ID 512 字符／正则、重复绝对路径归一化、项目／拓扑整表身份二次强校验及显示数字二次筛选；标题保原简短显示投影：trim、显示控制字符换空格、孤立 UTF-16 surrogate 换 U+FFFD，完整 emoji 保持。
- 删除 60 秒 cursor idle deadline。继续保留真实页请求 pending、实际发布回执、generation／offset 接续与单次 settlement。未成功发布的页退出 cursor。
- 普通 source 失败（包括来源返回带 `closeUnknown` 的错误）只生成所属 `topologyUnavailable`／`unavailable`；已发布元数据保留，其他来源继续。原 Git 服务继续持有自己的真实未知资源；catalog 无连接广域 poison。
- 每次真实读取 Promise 均观察至收口。并行读取、外层 next、逐层 generator return 和发现 iterator return 均计入 `assertClosed()` 的真实 pending；return 沿 finally 实际 await。`retire()` 即时退休显示，异步 `drain()` 等原 next／return／发现 finally 后才返回。旧 generation 的异步回包只推进旧 stream，await 后按原 cursor generation 退出，保留新 cursor 的页与 metadata。

## 与父任务的接线契约

新增可选 `Sources.streamSessions?(cwd): AsyncIterable<SessionMeta>`；父任务负责在 AgentBridge／AgentService 注入发现流。已有 `listSessions(cwd)` mock／调用方继续兼容。

流允许相同 `(cwd,path,id)` 多次发布：首条展示可用元数据，后续条补齐最终 mtime／name／preview／tokens。目录透传每次更新，未增加 DTO 字段或独立批次协议；Rust 采用同目标更新并保持行身份，最终排序沿既有 metadata／mtime 规则。跨来源的到达顺序由真实就绪顺序决定，项目头固定顺序、每条会话之前始终有所属 worktree。来源只透传实际 metadata 事件，catalog 无终段重发；最终展示排序归原 Rust 终段采用路径。

父任务需在 AgentService shutdown 的原 retirement 后 `await projectCatalog.drain()`，再作 `assertClosed()`；发现流 finally 需等待其原 `scan.result`，由既有 Promise 链接完整 FS owner。普通来源错误无 catalog poison，Git 实际未知资源继续归 GitService。

本分工未修改 Rust、Bridge、AgentService、Discovery、SDK、认证、真实 profile、网络或业务写入。

## 定向验证

先编写简化回归；首次默认 worker 执行在 40 秒外层期限结束，未形成红灯断言收据。随后固定单 worker 执行并修复直接旧测试中串行到达顺序、广域失败隔离和单页结束假设。旧 parser 测试中负零／小数写法／重复键／额外字段的历史强拒断言已与当前共享解析器语义对齐；本轮未修改共享协议解析器。

命令：

```sh
./node_modules/.bin/vitest run tests/unit/host/core/host-project-catalog.test.ts tests/unit/host/core/project-catalog-simplification.test.ts --maxWorkers=1 --reporter=verbose
```

覆盖：临时 synthetic 三项目中一处 Git 悬置、一处 session stream 悬置时第三来源先发布；真实 JSON 编码与 G1 帧尺寸；同项目分支并行；大热桶公平性；1700 行按字节装页、无逐行一页；同 path／id 元数据重发；旧代在途刷新隔离；长暂停 cursor 保留；已返回来源失败可明确重试；部分 stream 失败只标所属源；退休后等真实 Promise。原直接测试继续覆盖临时 profile／真实发现和 G1 管道、跨项目选择及实际 Git 工作树。

最终定向执行：两个文件全部 17 项通过（总计 3.78 秒，断言执行 193 毫秒）；所属文件 `git diff --check` 通过。验证收据仅覆盖该源码快照及定向本机进程。未执行类型检查、全仓检查、GUI、真资料、Auth、联网、安装或提交。

## 接续：真实 ready 合并与关闭链

- 红灯复现：3000 条现成数组经 `listSessions` 为 3 页，经同步 async stream 为 3002 页；单次 `await Promise.resolve()` 跑完前，advance 的多层 then 尚未入 ready，被误判为慢源。
- merge 在无 ready 时沿既有 `setImmediate()` 让完整微任务链推进，再决定发布 boundary。无新增时间 deadline、软件行数门或轮询；真实悬置 Git／会话源保持独立，其他 source 照常发布。
- 两种来源绿灯均精确为 2 页：项目头 **154 B**，工作树与 3000 条会话 **266846 B**，按真实 G1 response JSON 编码测量，每页均守原物理帧尺寸。1700 条长标题／长路径直接集成用例继续核按字节拆页。
- 新关闭回归先复现 `drain` 缺失，再以 held next 和 held source finally 两阶段核验：retire 后拒新请求；next 返回后 finally 仍悬置时 `drain` 保 pending、`assertClosed` 仍报 pending；finally 实际结束后 drain 返回且 assertClosed 通过。
- 显示名回归先红后绿，覆盖项目／分支／会话 label 的控制字符、孤立 surrogate 和完整 emoji；无恢复路径／ID gate。

接续最终执行同上两文件定向命令：20 项全部通过，2.29 秒（断言执行 309 毫秒）；所属文件 `git diff --check` 通过。未执行类型检查、全仓、GUI、真实资料、Auth、网络、安装或提交。真实 AgentService shutdown 接线和 Discovery scan.result 闭环由父任务及另一分工负责。
