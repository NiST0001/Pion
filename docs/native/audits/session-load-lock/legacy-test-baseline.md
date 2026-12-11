# 相关旧失败：隔离 HEAD 基线核查

## 结论与范围

`6851d0f7b6a3fea55020f58129ff30396771163c` 基线与当前源码副本，**相同六个指定用例均失败，失败断言／超时一致**。六项均有独立基线复现收据；此次指定集合内未发现当前新增的 mode 失败。其余用例未执行，整套测试健康度及真实 SDK／GUI 行为保留各自验收范围。

本次仅新增本报告。生产、测试、当前 Git 状态及用户资料保持原样；无 checkout／stash／分支、安装、网络、外部 helper、GUI 或提交。

## 隔离方法

- 私有目录：`/tmp/pion-legacy-baseline-mnOFOa`，保留源码副本、verbose 日志及 JSON 收据。
- baseline 用 `git archive 6851d0f7` 仅提取 `src/`、`tests/`、`package.json`、`tsconfig.json`、`tsconfig.node.json`、`tsconfig.test.json`、`vitest.config.ts`；current 用同一组路径复制当时工作树。各自链接已有 `node_modules`，各以独立 `--root`／`--config` 运行。
- 两侧使用同一 Node `v26.15.0`（`$HOME/.local/share/vite-plus/js_runtime/node/26.15.0/bin/node`）、Vitest `4.1.12`、已安装 SDK `1.4.0`。package／Vitest／三份 tsconfig 的 SHA-256 两侧逐项相同。
- 两侧使用相同的私有 `HOME`、`XDG_CONFIG_HOME`、`XDG_CACHE_HOME`、`PI_CODING_AGENT_DIR`、`PION_USER_DATA_DIR`、`TMPDIR`，均位于该私有目录。fixture 自建临时文件并按原 afterEach 收尾；SDK client、模型调用与窗口端口均由指定夹具 stub/mock 提供。
- 运行前阅读四份相关夹具及目标路径：目标用例无 `git init`、真实资料读取或外部 helper 派发。AgentBridge permission fixture 显式注入临时 userData／agent 根；model fixture 用 prototype 白盒对象；capability fixture 的 catalogue、RPC、trust／metadata 接缝均为 mock；policy pipe 用内存 duplex stream。
- 四份测试中三份两侧字节相同；host-policy-pipe 仅 current 增加一个 mode fact 用例，该新增用例在本次筛选中跳过。

## 逐项结果

下列编号各计一个用例，baseline **6 失败／0 通过**，current **6 失败／0 通过**。

| # | 文件与准确用例名 | baseline | current | 归因边界 |
|---|---|---|---|---|
| 1 | `tests/unit/host/core/host-policy-pipe.test.ts` → `rejects oversize before admitting a request` | 30000 ms 测试超时 | 同样 30000 ms 超时 | 已在基线复现。旧夹具只写长度 `0x4001`（16385）的 header；基线 pipe 的 `LIMIT` 已为 1 MiB，继续等待正文。 |
| 2 | 同文件 → `client retires on invalid 'questions' response value` | Promise 返回 `{ timeoutMinutes: 301 }`，旧 rejects 断言失败 | 相同返回值与断言失败 | 已在基线复现。此项为断言失败；实际 30 秒超时属于 #1。基线 question parser 已按真实 Node timer 上限校验，301 在有效域内。 |
| 3 | `tests/unit/agent/agent-bridge-policy-pipe.test.ts` → `YOLO skips ordinary prompts, retains deny and epoch checks, and rejects ComputerUse` | `h.authorize()` 返回函数，旧 rejects 断言失败，行 117 | 相同返回形状与失败点 | 已在基线复现。执行到旧 `pion_computer_observe` 拒绝断言时失败；此前该用例内 deny／epoch 断言已执行。 |
| 4 | `tests/unit/agent/native-model-control-simplification.test.ts` → `uses provider/id for one SDK setter each, preserves the dirty hint and reports actual clamped thinking on read` | `revokeComputerUseAgent` 期望 2 次，实际 0 次，行 89 | 相同次数与失败点 | 已在基线复现。用例在 revoke 断言停止，后续 metadata／clamp 断言未执行。 |
| 5 | 同文件 → `uses only an identity sample before dispatch when the owned session receipt is missing` | `setModel` 返回 undefined，旧 `identity unverified` rejects 断言失败，行 163 | 相同返回值与失败点 | 已在基线复现。基线 mutate 已直接调用 setter；identity sample 仍属于 read 路径。失败后的第二次显式调用断言未执行。 |
| 6 | `tests/unit/settings/capability-bridge.test.ts` → `capability Bridge control rejection receipts > releases a settled control even with a legacy closeUnknown tag` | `newSession` 期望 0 次，实际 1 次，行 338 | 相同次数与失败点 | 已在基线复现。此前 release、client 保持及 appliedRevision=1 断言已执行；后续 switchSession／prompt 断言未执行。 |

上述归因确认“指定失败已存在于 HEAD”。此次未追溯最早引入提交，亦未修改旧断言或加入生产 fallback。

## 执行与收据

每侧第一轮四文件筛选五项，均为 **5 failed / 0 passed**；baseline 86 skipped，current 87 skipped。最初 regex 未包含 Vitest 展开 `$method` 后的引号，#2 当轮跳过；随后以准确名称单独补跑 #2，两侧均 **1 failed / 0 passed**，各为 23／24 skipped。合计六个唯一目标用例，无重复计数。四次进程 exit code 均为 1。

执行模板（`SNAPSHOT=baseline` 或 `current`，`ROOT=/tmp/pion-legacy-baseline-mnOFOa`）：

```sh
cd "$ROOT/$SNAPSHOT"
HOME="$ROOT/home" XDG_CONFIG_HOME="$ROOT/xdg-config" \
XDG_CACHE_HOME="$ROOT/xdg-cache" PI_CODING_AGENT_DIR="$ROOT/agent" \
PION_USER_DATA_DIR="$ROOT/profile" TMPDIR="$ROOT/tmp" \
node ./node_modules/vitest/vitest.mjs run \
  --root "$ROOT/$SNAPSHOT" --config "$ROOT/$SNAPSHOT/vitest.config.ts" \
  tests/unit/host/core/host-policy-pipe.test.ts \
  tests/unit/agent/agent-bridge-policy-pipe.test.ts \
  tests/unit/agent/native-model-control-simplification.test.ts \
  tests/unit/settings/capability-bridge.test.ts \
  -t "$FILTER" --reporter=verbose --reporter=json \
  --outputFile="$ROOT/$SNAPSHOT-results.json"
```

第一轮 `FILTER` 为下列字符串（原样以 `|` 连接）：

```text
rejects oversize before admitting a request|client retires on invalid questions response value|YOLO skips ordinary prompts, retains deny and epoch checks, and rejects ComputerUse|uses provider/id for one SDK setter each, preserves the dirty hint and reports actual clamped thinking on read|uses only an identity sample before dispatch when the owned session receipt is missing|releases a settled control even with a legacy closeUnknown tag
```

补跑沿同一 env／root／config，仅指定 host-policy-pipe 文件及 `-t "client retires on invalid 'questions' response value"`；输出另存 `$SNAPSHOT-questions-results.json`。

收据：`baseline.log`、`current.log`、`baseline-results.json`、`current-results.json`、`baseline-questions.log`、`current-questions.log`、`baseline-questions-results.json`、`current-questions-results.json` 均位于上述私有目录。第一轮 UTC 起始时间分别为 `2026-12-11T09:02:59.910Z`／`09:03:30.384Z`，补跑为 `09:04:14.983Z`／`09:04:15.367Z`。

当时 current `src/main/agent/agent-bridge.ts` SHA-256：`be4cdcc257f034a72b3b5b80c52a0e7b3682a2d57a1e1c9c476fdc61be805630`；`src/host/policy-pipe.ts`：`c9ab048e00daa9fd2f79001a9f5244c84ca4e30f2ee10d8f7f011a648da9fad7`。后续并行编辑以新快照另计。

## 本轮六项旧断言修正收据

仅调整上表六项已在基线与 current 独立复现的旧断言及退役 stub；四文件既有 mode fact、权限／deny／epoch、实际 SDK owner／迟到回执及 writer 生命周期覆盖保留，生产源码和运行窗口保持冻结。先阅读对应夹具、当前功能契约的模型读写、提问 timer、103 项清理和 ComputerUse 退役章节，再按当前契约更新：

1. oversize header 改为真实物理帧上限 `1 MiB + 1`，明确核授权尚未准入，并等待实际 stream close 和 process-exit confirmation。
2. questions 非法值改为 `floor(0x7fffffff / 60000) + 1`（35792 分钟），保后续 client retirement；原 owner Store／lease 用例核 301 分钟可保存并经 pipe 读取。
3. YOLO 用例移除已退役 ComputerUse 特例，继续核普通提示跳过、deny 独立生效、旧 epoch 失效及明确新授权；移除无用 revoke stub。
4. 模型 setter 用例仅移除已退役 revoke 断言／stub，保每个 SDK setter 单次调用、metadata dirty hint、实际 thinking clamp 和偏好 owner 覆盖。
5. 无 owned receipt 时直接单次 setter、零 State／目录预读；同例 read 仍拒实际 State 身份失配，并通过后续明确 read 采用当前真实值，零重复 setter。
6. 已 settle 的 legacy closeUnknown control 释放后，明确能力保存正常沿原 client `newSession` 完成（未落盘路径无 switchSession），恢复原精确模型／思考档及 `/plan exit`；原文件的实际 pending、SDK 错误及迟到旧 runtime 覆盖保留。

离线执行四文件完整定向集合，最终 **4 文件／92 用例通过**，exit 0，耗时 1.40 秒（Vitest 本次报告）；包括原 mode fact 用例。使用当前工作树、已有 `node_modules`、Node `v26.15.0`，仅 fixture/mock，无真实 SDK agent、用户资料／profile、Git 写、GUI、Auth、联网、安装或提交。隔离 HOME／XDG／Pi／profile／TMPDIR 统一位于 `/tmp/pion-legacy-correction-TYZnfJ/`；命令与前述模板相同，省去 `-t` 筛选并直接运行当前工作树四文件。最终 verbose 日志及 JSON：`final.log`、`final-results.json`。

修正过程中两次完整四文件检查各为 91 通过／1 失败，均继续停在第 6 项旧后续断言：实际未调用 switchSession；真实原模式恢复仅调用一次 `/plan exit`。两处已按上述原 client newSession 路径改为精确断言，保留旧中间收据 `run.log`／`results.json`；第二轮日志曾用 final 文件名，已由最终成功轮覆盖。未发现本轮六项以外故障。四文件 `git diff --check` 通过。fixture 类型接口未变，本子任务未另跑 Node／test typecheck、构建或实机验证；后续总体检查由父任务统一记账。
