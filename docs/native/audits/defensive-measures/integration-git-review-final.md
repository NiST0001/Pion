# Git 审查 UI 与 shared 最后余门

## 独占修改

- `src/shared/desktop-protocol/native-p4-git.ts`
- `native/gpui/src/workbench/git/review.rs`
- `native/gpui/src/workbench/git/review_tests.rs`
- `tests/unit/host/native/native-git-review-final.test.ts`

保留开始时已有改动；未编辑 Git 服务、业务 Window、agent_wire 或全局台账。

## 清理结果

- shared history cursor 只核非负 safe integer，删除额外 32 位页界限及无用页大小常量 import；原 revision 格式保持。
- shared Git args 接受扩展字段，仍核所需字段、明确确认、目标 path、digest、真实 receipt 字符串、策略及选区结构。删除已失效的 text 长度参数；路径／Git 分支本身的格式保持。冲突用户正文保完整字符串，含空串、Unicode、NUL 和控制字符。
- `ConflictContent::parse` 删除 192 KiB 二次序列化拒绝、receipt 的 128 字节／字符政策及正文长度／NUL 政策；原 schema 必需字段、三方 stage／mode 配对、缺失侧、binary／truncated 和编辑资格保持。
- UI 删除手动正文的 `FRAME_BYTES` 二次预编码门及所有调用，提案、确认复核和按钮资格只沿原目标、实际预览 receipt、当前完整编辑字符串、输入状态与只读／pending 资格。真实 G1 编码失败仍归原 request 当次错误，未增跨层机制。
- 删除超限正文替换提示和旧 96 KiB 文案；正常预览、pending 只读副本与冻结确认均传完整正文。差异 truncated 提示保留，旧 120 行／64 KiB 固定数值退出。
- 冲突结果允许额外 metadata，原 outcome、changed 和 refreshRequired 所需事实保持。

## 实际验证

1. `./node_modules/.bin/vitest run tests/unit/host/native/native-git-review-final.test.ts`：**3 passed**。纯 shared parse，无 Git／SDK／profile IO。
2. 从当前 `review.rs` 提取真实 ConflictContent 结构／parse／资格与 conflict_receipt，从 `review_tests.rs` 提取两项纯回归，使用 `rustc +1.98.1 --test` 和已有 serde／serde_json rlib：**2 passed**。覆盖大正文／控制字符／长 receipt 完整保留、缺字段／错误类型／阶段配对及结果必需字段。临时产物已回收。最初尝试遇缓存编译器／serde_core 不匹配和本地 1.95 工具链 manifest 缺失；最终沿现有 1.98.1 匹配缓存完成，未安装或重编依赖。
3. 指定文件 `git diff --check` 通过；精确 grep 确认 shared／review 已无 `GIT_CONFLICT_TEXT_BYTES`、`FRAME_BYTES`、`CONFLICT_JSON_BYTES`、`valid_conflict_text`、`content_fits_request`、96 KiB、receipt128 或 history32位页门。

未执行真实 Git、GUI、SDK、网络、profile 读写、应用／crate 构建或全仓类型检查；完整 GPUI UI 编译与实际窗口验收仍归父级集中验证。

## 父级精确交接

- `native/gpui/src/agent_wire.rs:411` 的 `pub(crate) const GIT_CONFLICT_TEXT_BYTES: usize = FRAME_BYTES;` 已无生产调用，仅该文件约 1214–1216 行纯测试仍作 fixture 长度使用。父级可删该导出，并将这些 fixture 长度改为测试局部常量；本批按独占边界未编辑。
- `docs/feature-contracts.md` 的旧冲突 32／192 KiB、差异 120 行／64 KiB 契约由父级统一同步；本报告记录本批源码新状态。AGENTS 已复核。
