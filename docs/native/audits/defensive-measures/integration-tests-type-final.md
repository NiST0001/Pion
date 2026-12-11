# Tests 类型与旧额度断言收尾

## 范围

本批只编辑 `tests/` 内 TS 测试及本报告，生产源码未改。进入前检查工作树，保留此前全部修改。结合 `final-*.md`、`integration-*.md` 与当前实际接口处理 test tsconfig 的错误；历史报告中的待接线结论按后续集成报告与当前源更新理解。

## 修改

- `tests/unit/host/native/native-display-settings.test.ts`：删除已退休 `NATIVE_DISPLAY_LIMITS` 导入，完整保留超旧额度 metadata；内存 IO fixture 接实际 `readFile`。普通／legacy-tagged 读取拒绝后显式重读，坏 JSON 保源；实际 pending 继续等待 shutdown。
- `tests/unit/host/native/native-p4-git.test.ts`：删除 conflict 字节常量，完整接纳 Unicode 大正文和转义内容；原真实 review receipt、格式、确认、二进制与已裁剪来源测试保留。
- `tests/unit/host/native/native-thinking-summary.test.ts`：删除旧 summary quota，完整 Unicode 正文接纳；实际 Responses 来源、私有 reasoning、final/snapshot 所属继续核验。
- `tests/unit/media/tool-images.test.ts`：删除已退休 byte/base64/count 导出，改为小型本地 metadata fixture 的完整接纳，覆盖旧 96 KiB、4 图、128 部件、512 源尺寸门外的内容和原 partIndex。显式调用方传入的预算、canonical base64、PNG/JPEG 结构及 MIME 测试保留；512 只作生成目标。无实际图像解码执行。
- `tests/unit/settings/subagent-settings.test.ts`：改用实际 setting keys，保正安全整数与真实 signed-32-bit timer（35791/35792 分钟边界），接纳 101 并发、1001 轮次、301 分钟，默认值及精确模型／思考身份保留。
- `tests/unit/agent/{final-a-b-recheck,native-message-identity-scope,native-model-control-simplification,plugin-resource-refresh}.test.ts`、`tests/unit/settings/capability-bridge.test.ts`、`tests/unit/host/native/native-p4-model-control.test.ts`：删除 capability.quarantined 旧字段调用和永久锁预期。已收口 legacy-tagged 控制／替换错误结束本次，允许后续明确应用；真实 apply/control Promise、实际退休、迟到身份、FIFO 与原 SDK wait 测试保留。
- `tests/unit/host/native/native-p4-auth{,-source}.test.ts`：对已接纳操作的 `NativeBusinessWriteCompleted | NativeP4AuthState` 返回值作真实分支断言；原 challenge/link/operation 身份、实际 pending、shutdown 和私有响应测试保留。
- `tests/unit/host/native/native-final-c-d-recheck.test.ts`：mock source snapshot 补完整 `state/challenge` 字段，仍核单次 accepted auth intent。
- `tests/unit/host/native/{native-final-node-io,native-remote-resources}.test.ts`：删除已退役 DNS/public-address façade 与 resolve port。普通 HTTP(S) URL、原系统 opener、request/response/socket 实际 close 保持；撤去已删的 DNS pin、socket-IP 拒绝、cookie/压缩拒绝和全实例单 pending 断言。保格式与真实选择 owner。
- `tests/unit/host/core/host-agent-event-chunks.test.ts`：对真实 chunk.data 字段作 string 分支断言后完整重组，保原事件顺序、writer callbacks 与请求所属。

未用 Infinity／NumberMax 重建已删配额；未跳过权限、格式、真实 pending、原子发布、CAS 或大正文完整性断言。Source 公式计费和真实 permission 语义未改。Auth/plugin 沿一次明确意图，普通错误零自动重发；无默认 host 120s timer，明确 deadline 继续执行。Event/Response chunks 保完整逻辑载荷，物理 G1 帧保持；nodes/metadata 软件预算和 model page32 接受门均沿本轮实际源语义，未在测试中恢复。

## 实际验证

1. `npm run typecheck`：执行两次，均在 node project 被以下生产源错误挡住：
   - `src/main/agent/agent-bridge.ts:1714`：`timeoutAt: null` 与当前 number 类型冲突。
   - 同文件 `:1910`：`number | null` 与当前 number 类型冲突。
   此处归父级源码 owner，本批未越界修改；无 host deadline 的 nullable timeout 类型及消费者需由对应 owner 联查。
2. 为获取被 npm 的 `&&` 遮住的实际测试诊断，执行 `./node_modules/.bin/tsc --noEmit -p tsconfig.test.json`。最终输出仅上述两个生产源错误，**无 tests/ 诊断**。完整 typecheck 尚待父级源错误修复后确认。
3. 少量纯 mock／内存 fixture：
   - `final-a-b-recheck.test.ts`、`native-thinking-summary.test.ts`、`host-agent-event-chunks.test.ts`：3 文件、8 项通过，日志 `/tmp/pion-test-type-fixtures.log`。
   - `native-display-settings.test.ts`、`plugin-resource-refresh.test.ts`：2 文件、25 项通过，日志 `/tmp/pion-test-type-mock-display.log`。Display 文件 IO 全 mock，plugin 无实际 SDK/CLI。
4. `git diff --check -- tests/` 通过。静态搜索确认上述已删除导出在 tests TS/MJS 中无剩余引用。

其余修改测试仅类型与静态核对；未运行全仓 suite、真实 SDK、网络、Auth、图片解码、生图、OS、PTY、Git 写、profile 或 GUI。现有其他分组/owner 的历史收据保持各自范围。
