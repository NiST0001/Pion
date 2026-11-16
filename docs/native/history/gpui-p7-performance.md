# P7 独立性能证据工具

## 交付与状态

源码入口：`scripts/native-performance.mjs`、`scripts/native-performance-cli.mjs`；离线 fixture 回归：`tests/native/native-performance.test.mjs`。

本次仅编写源码/回归及静态复核，未执行工具、真实 `/proc`、GPU、GUI、测试、构建、安装或网络操作。G7 实机性能、完整业务对照、跨平台和退出资源验收保持待验。

依据：[迁移计划第 10 节](../migration/gpui-migration-plan.md#10-性能目标与比较方法)、[渲染性能采样](../../renderer-performance.md)、[P0 历史测量提案](gpui-p0-performance-targets.md)。当前无数值目标；历史提案阈值无签收效力。历史 Electron 组件记录限定软件合成路径，须与当前真实路线和完整业务窗口分别记账。

## 授权与范围

模块 import、collector 构造、`report()` 均无文件系统访问或系统探测。只有显式 `sample()` 才读取 Linux `/proc`，CLI 只有显式执行后才读取指定配置并采样。目标应用由调用方独立启动，采样器仅接收指定 PID/starttime、caseId 和来源快照 metadata；缺任一项即拒绝。

执行前另获指定实例的 `/proc` 只读采样及新报告文件写入许可；应用启动、GUI、真实 PTY、剪贴板、GPU/驱动收据采集、认证/模型及网络各自另行授权。工具无进程启动/停止、marker 清理、账户 socket 或 GPU 驱动探测，亦无提权路径。

`/proc` 权限由实际 Linux 用户和挂载策略决定，`smaps_rollup` 可能因 ptrace/hidepid 等规则拒绝；缺测保留原状态。外部提供的 CLK_TCK 需来自该目标环境的真实事实，并注明 source；工具自身无需运行 `getconf`，缺 CLK_TCK 时 CPU 百分比保 unknown。

## API 与进程口径

- `parseProcStat(text)`：仅投影 pid、ppid、starttime 和 utime+stime ticks；支持 comm 含空格/括号，丢弃 comm。
- `parseSmapsRollup(text)`：独立返回 PSS/RSS KiB，缺字段为 missing，绝无补零。
- `createPerformanceCollector({fs, clock, root, caseId, metadata, declaredRoles, clkTck})`：注入兼容 `node:fs/promises` 的端口和毫秒单调时钟。`clock` 必须映射至 metadata.clockDomain；工具无自动时钟校准。
- `sample()`：显式逐次采样；重入/关闭后拒绝。`report()` 返回独立副本。
- `addMark()` / `addReceipt()`：仅接受有界 typed metadata 投影，保 capture time 与来源 receipt。
- `close()`：仅关闭本 collector 持有的 stat FD；失败保 unknown，保留原句柄/close Promise；重复调用只观察同一结果，不再次 close。目标进程生命周期独立。
- `summarizeSamples(values, {startMs,endMs})`：对实际输入作 nearest-rank p95/p99，保留原值、数量及有限窗口。空数组为 pending/null；调用方负责把真实样本绑定至该窗口，函数无需补帧或生成数据。
- `compareConditions(a,b)`：相同 case 与 metadata 条件返回 qualified，否则 notComparable 并列差异；两者均仅表示对照范围。
- `writeNewReport(fs, output, report, 'json'|'md')`：显式新文件 `wx`、0600，保已有文件。写入/close 失败向上传递，可能保留部分新文件；无自动清理/覆盖/重试。

采样枚举 `/proc` 的数字 PID，仅读取 stat；经 root starttime 和 ppid 链筛选整个可见树，包含 Node/SDK、worker、PTY/helper 的实际后代。候选目标各自持有 stat FD，在读取 smaps 前后重读 held stat 与路径 stat，并重核祖先身份。先前已持有的 PID/starttime/ppid 保留于后续采样；PID 复用、换父、祖先换源、失读或退出均使对应项 unknown/missing，拒绝把替代实例并入原身份。角色仅取调用方 `declaredRoles` 的精确 pid/starttime tuple，枚举出的其他后代标 undeclared；无 argv 推断。

报告进程仅保 pid/starttime/声明角色及资源字段，ppid 仅用于内部身份核验。无 cmdline/environ、正文、图片、凭据、用户配置或完整 argv 输出。输入 metadata/source/receipt ID 应使用专用非敏感标识，避免在标签内放用户内容。输入端额外字段全部丢弃；错误仅投影已知 errno 或固定分类。

### 局限与总量

`treePssKiB` 仅对当前可读、身份核准、无 census 缺口的观察集合返回 qualified 数值；任一缺口返回 unknown。该数值描述一次有起止时间的顺序遍历，附 `observed census only` 限定。短命进程、扫描间新建/重设父关系、轮间已消失的后代和内核提供的可见集合仍有观察缺口；轮询结果保 polling 局限，完整创建/退出集合需要另有进程生命周期证据。

RSS 每进程单列，共享页 RSS 无树总和。CPU 保各进程真实相邻 capture time、ticks 差值、CLK_TCK source 和单核 100% 百分比；新进程、计数倒退、缺前值、缺时钟事实或窗口异常为 unknown，无跨不同窗口的虚构树 CPU 总量。smaps 缺失、权限拒绝及普通读取错误均逐项记录。树 PSS 与 GPU 内存分别报告。

GPU 路线 metadata 为调用方声明，measured/VRAM 默认 unknown。外部 `gpuAllocator` 观测有独立 source/receipt，未自动改写为完整驱动 VRAM。

`observedNoRoot` 只说明本次可见 census 未见 root；已有 descendant 继续保原身份及未知项。profile、stdio、helperFS 仅接受独立外部 receipt，报告固定 `releaseState: notInferred`。root 消失、collector FD 关闭、窗口关闭均无全树 released 推断。

## 启动、帧与外部凭证

marks 格式：`{kind, caseId, clockDomain, source, receiptId, atMs, capturedAtMs}`。时钟域须与 metadata 一致，capture time 至少为事件时刻。不同源时钟须由调用方先完成真实映射，工具保留 pending 项，无自动对齐。

| kind | 允许的 typed source | 范围 |
| --- | --- | --- |
| coldStart / warmStart | launchIntent | 应用冷/热启动起点，缓存定义见 metadata |
| firstVisible | presentationFeedback | 目标窗口实际呈现凭证 |
| firstInteractive | verifiedInteraction | 目标内容和交互动作完成的独立凭证 |
| handshake | protocolReceipt | 私有协议握手 |
| backendReady | backendReceipt | 对应业务后端就绪 |
| modelRequest / modelResponse | providerReceipt | 真实模型请求/响应独立时刻 |

未提供 mark 的对应状态均 pending。工具保独立事件，时间差由具备同轮/同请求关联的调用方计算；无 spawn→首帧、handshake→可交互替代，无自动派发模型请求。

外部 receipts：`{kind, caseId, source, receiptId, capturedAtMs, state, unit, value?}`；kind 为 gpuAllocator/rustFrame/clipboard/profile/stdio/helperFS，state 为 observed/unknown/missing，unit 为 bytes/ms/count/none。仅保原观测数值；无外部原始数据时维持 pending/unknown。rustFrame CPU 耗时与实际呈现帧必须用独立 source 标识，各自有限窗口统计；统计函数保实际样本，不扩展为全部会话分布。

## 配置与 CLI（执行待授权）

最小配置示例的 PID/starttime/哈希/环境均为占位，后续须显式替换为所属真实实例事实：

```json
{
  "caseId": "idle-short",
  "root": {"pid": 12345, "starttime": "123456"},
  "metadata": {
    "sourceSnapshot": "sha256:source", "dataHash": "sha256:fixture",
    "fontsHash": "sha256:fonts", "frontend": "gpui", "scope": "business",
    "windowSize": [1280, 820], "scale": 1, "motion": "enabled",
    "compositor": "explicit-compositor", "gpu": "explicit-gpu",
    "driver": "explicit-driver", "hardwareSoftware": "hardware",
    "machineId": "isolated-host", "os": "linux",
    "cacheCondition": "app-cold-os-cache-unknown", "clockDomain": "collector-monotonic"
  },
  "declaredRoles": [{"pid": 12345, "starttime": "123456", "role": "root"}],
  "clkTck": {"value": 100, "source": "explicit-target-clock-fact"},
  "marks": [], "receipts": []
}
```

```sh
# 仅展示后续授权用法，本次未执行。
node scripts/native-performance-cli.mjs --pid 12345 --case idle-short \
  --config /explicit/metadata.json --output /explicit/new-observations.json \
  --samples 30 --interval-ms 1000 --format json
```

CLI 显式 count/interval；实际窗口使用 clock 实测，读取耗时会延长周期。模块 `runPerformanceCli(args, {fs,clock,sleep})` 支持全离线 fixture。report 输出含采样窗口、原值、marks、receipts、缺口和 collector handle close 状态，无性能 pass/fail 判定。

双端对照固定 dataHash/fontsHash、窗口/scale/motion、业务 scope、compositor/GPU/driver/硬件软件路线、机器/OS、缓存条件和时钟域；frontend/sourceSnapshot 分别保 GPUI 与 Electron 身份。条件变化进入 notComparable，原型/组件与完整业务界面分别分组。历史软件路线数据保原限定范围。

## 回归与后续

回归源码覆盖 stat 特殊 comm、惰性构造、metadata 白名单、PSS/RSS、CLK_TCK/真实窗口、缺 PSS、权限与普通错误、PID 复用/换父/root 消失、空 percentile、同条件对照/路线差异、typed mark、外部收据及 `wx` 保源。当前全部未运行。

后续按统一验证节奏另获离线测试许可，再分别申请真实进程树、GUI 呈现/交互、GPU allocator 与驱动、长期趋势和完整 Electron baseline 对照；所有观测保源码快照及同条件范围，G7 仍待验收。
