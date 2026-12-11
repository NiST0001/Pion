# agent_wire 请求验证余门清理

## 修改范围

仅修改 `native/gpui/src/agent_wire.rs` 的请求验证 helper、调用与相关测试；Incoming、握手、帧长度、正文／索引采用和 response/event chunk 重组保原实现。

- `text` 删除长度参数及全部本文件调用配额，保非空及身份／OS 路径的 NUL 格式。
- Send、ConversationSend、QuestionResolve.value、Git 冲突正文接受 Unicode／NUL；QuestionResolve.customAnswer 保 shared 的非空白和 NUL 格式。
- 删除 history liveProbes 的 256 项、512 字符、30002 字节限额和 anchor／target／revision 长度限额，保前缀、去重及快照／续块组合格式。
- history page/index、display collections、references list 接受正 safe integer 页数；Git history offset 删除额外 32 位页界限。
- ReferencesList.query 允许长文本及控制字符；附件路径允许 Linux 合法控制字符并保 OS NUL 格式；display 路径保绝对路径。
- 删除 DisplayLayoutSet 8192 字节、ReadingSet 偏移绝对值上限、clipboard byteLength 本地软上限、saved rewind target 12 KiB、operation 名 64 字符和 generated binding 256 字符门。
- maxRepairAttempts 保非负 safe integer；业务 args 普通负数／小数按 shared 接纳，身份字段仍核 safe integer。
- 通用字段 helper 只核必需字段；Resume.expectedLeafId、CapabilityUpdate.cwd 和 ConversationSelect.viewEpoch 用显式 optional 校验，避免宽松字段 helper 的短路旁路。
- shared 明确保留的 closed schemas（业务根信封、sessions rewind、verification args、generated binding）继续核原格式；Git 冲突 helper 接受扩展字段，并核正文策略已有 reviewReceipt 格式。
- 权限 resolution、build/plan、opaque UUID、真实 owner／sequence／ticket／readOnly 保留。

旧配额与扩展字段拒绝断言改为接纳；新增综合回归覆盖长目标、长／含 NUL 正文、控制字符 query／附件路径、超旧页数／偏移、长 generated binding、长 operation、业务小数及全部合法权限 resolution。

## 实际验证

```sh
PION_WIRE_TEST_NODE="$(command -v node)" \
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home \
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target \
cargo +1.98.1 test --offline --manifest-path native/gpui/Cargo.toml \
  --lib agent_wire:: -- --test-threads=1 --include-ignored
```

最终结果：**43 passed；0 failed；0 ignored**。原 42 个相关测试（含显式 Node stdio-only owner peer）与新增综合测试全部实际执行。日志 `/tmp/integration-wire-validators-final.log`。`git diff --check -- native/gpui/src/agent_wire.rs` 通过。无 GUI、认证、提供商请求或真实 profile 写入。

## 父级集成提示（超出独占文件范围）

- `src/shared/desktop-protocol/native-p4-git.ts` 的 history cursor 仍有 `0x7fff_ffff - GIT_COMMIT_TREE_PAGE_SIZE` 额外上限；Rust 本轮已只核非负 safe integer，父级需同步 shared 接受端。
- `native/gpui/src/workbench/git/review.rs` 仍使用 `GIT_CONFLICT_TEXT_BYTES` 拒绝编辑正文长度和 NUL，且展示旧「请求总预算 96 KiB」文案；这些调用归父级／对应文件 owner。本轮未修改。常量仍被该文件导入，本轮保导出，agent_wire 接受端已退出此正文配额。
- 本轮报告作为原清理实账的验证附件；AGENTS 与全局功能约束由父级统一同步。
