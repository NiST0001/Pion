# main → GPUI 完整逐文件差异表

> 合并前固定快照的静态评审附件；下列 615 路径及行数保持该基线。实际源码已按 main 优先原则整合、索引冲突已解决，合并尚未提交；当前状态与取舍见 [同步决策表](gpui-main-sync-review.md#7-已批准取舍与源码整合结果)。

## 固定口径

- base：`3af6c7e572d60ebb41d4130471b9f54e6c2718b1`
- GPUI：`9d038715eb5564c5ab57a2a762baf9af3de4de64`
- main：`55857cb0df67295151560bed70db53f6b3b91b20`
- 增删行分别取 base→各侧的 `git diff --numstat --no-renames`，完整路径以两侧差异并集计数。
- “—”表示该侧相对 base 沿用原路径内容。
- “文本可拼接”表示临时 `git merge-file -p` 返回成功；语义与依赖继续按决策编号审阅。
- “main 单侧”包含会影响 GPUI 新消费者的接口删除；D01/D10/D14/D16 等已在主报告单列。
- 关联评审为导航索引；同文件多个职责与测试需随实际实现共同核对。GPUI 保留路径的联动范围在落地时逐调用点确定。
- 总计：共同修改 53；main 单侧 178；GPUI 单侧 384；并集 615。

## 1. 共同修改：文本冲突预测（32）

| 路径 | main 操作 | main 增删行 | GPUI 操作 | GPUI 增删行 | 文本预测 | 关联评审 |
| --- | --- | --- | --- | --- | --- | --- |
| `AGENTS.md` | 修改 | +24 / −24 | 修改 | +12 / −2 | 文本冲突（1 段） | D08、D10–D13、D23–D26、D29 |
| `docs/feature-contracts.md` | 修改 | +65 / −57 | 修改 | +107 / −2 | 文本冲突（1 段） | D08、D10–D13、D23–D26、D29 |
| `src/main/agent/agent-bridge.ts` | 修改 | +611 / −264 | 修改 | +1736 / −149 | 文本冲突（23 段） | D01–D04、D09–D11、D16 |
| `src/main/agent/runtime-host.ts` | 修改 | +3 / −1 | 修改 | +92 / −18 | 文本冲突（1 段） | D09、D16 |
| `src/main/app-settings.ts` | 修改 | +31 / −25 | 修改 | +24 / −7 | 文本冲突（3 段） | D05 |
| `src/main/atomic-json-file.ts` | 修改 | +2 / −1 | 修改 | +7 / −1 | 文本冲突（2 段） | D06 |
| `src/main/capability-settings.ts` | 修改 | +39 / −72 | 修改 | +63 / −19 | 文本冲突（3 段） | D09、D16 |
| `src/main/command-runner.ts` | 修改 | +145 / −40 | 修改 | +129 / −69 | 文本冲突（6 段） | D17 |
| `src/main/index.ts` | 修改 | +86 / −49 | 修改 | +127 / −46 | 文本冲突（6 段） | D01、D04、D18、D30 |
| `src/main/plugin-manager.ts` | 修改 | +61 / −16 | 修改 | +104 / −32 | 文本冲突（3 段） | D19 |
| `src/main/provider-auth.ts` | 修改 | +11 / −1 | 修改 | +72 / −5 | 文本冲突（2 段） | D30 |
| `src/main/provider-visibility.ts` | 修改 | +49 / −39 | 修改 | +88 / −25 | 文本冲突（4 段） | D05 |
| `src/main/question-settings.ts` | 修改 | +51 / −34 | 修改 | +141 / −31 | 文本冲突（4 段） | D05 |
| `src/main/session-organization.ts` | 修改 | +7 / −26 | 修改 | +5 / −2 | 文本冲突（1 段） | D11、D22 |
| `src/main/subagent-settings.ts` | 修改 | +4 / −2 | 修改 | +8 / −6 | 文本冲突（2 段） | D05 |
| `src/main/terminal-service.ts` | 修改 | +85 / −22 | 修改 | +94 / −19 | 文本冲突（7 段） | D20 |
| `src/main/theme-settings.ts` | 修改 | +30 / −17 | 修改 | +104 / −16 | 文本冲突（3 段） | D05 |
| `src/main/tool-permissions.ts` | 修改 | +70 / −75 | 修改 | +258 / −95 | 文本冲突（4 段） | D07、D08 |
| `src/main/verification.ts` | 修改 | +148 / −51 | 修改 | +110 / −28 | 文本冲突（9 段） | D17、D18 |
| `src/main/workflow-manager.ts` | 修改 | +236 / −81 | 修改 | +204 / −47 | 文本冲突（8 段） | D17、D18 |
| `src/main/workflow/runners.ts` | 修改 | +59 / −30 | 修改 | +84 / −7 | 文本冲突（3 段） | D17、D18 |
| `tests/unit/agent-bridge-message-revert.test.ts` | 修改 | +182 / −46 | 修改 | +176 / −33 | 文本冲突（5 段） | D01–D04、D10、D11 |
| `tests/unit/agent-bridge-send-queue.test.ts` | 修改 | +28 / −18 | 修改 | +190 / −0 | 文本冲突（1 段） | D02 |
| `tests/unit/capability-settings.test.ts` | 修改 | +62 / −8 | 修改 | +11 / −4 | 文本冲突（1 段） | D09、D16 |
| `tests/unit/projects.test.ts` | 修改 | +7 / −4 | 修改 | +45 / −25 | 文本冲突（1 段） | D29 |
| `tests/unit/subagent-settings-persistence.test.ts` | 修改 | +24 / −2 | 修改 | +69 / −6 | 文本冲突（2 段） | D05 |
| `tests/unit/theme-settings.test.ts` | 修改 | +24 / −6 | 修改 | +238 / −3 | 文本冲突（1 段） | D05 |
| `tests/unit/tool-permission-policy.test.ts` | 修改 | +155 / −216 | 修改 | +8 / −8 | 文本冲突（1 段） | D07、D08 |
| `tests/unit/verification.test.ts` | 修改 | +199 / −19 | 修改 | +8 / −5 | 文本冲突（1 段） | D17、D18 |
| `tests/unit/workflow-manager.test.ts` | 修改 | +237 / −88 | 修改 | +341 / −4 | 文本冲突（4 段） | D17、D18 |
| `tests/unit/workflow-runner.test.ts` | 修改 | +241 / −59 | 修改 | +31 / −8 | 文本冲突（2 段） | D17、D18 |
| `tests/unit/workflow-worktree-location.test.ts` | 修改 | +40 / −31 | 修改 | +52 / −2 | 文本冲突（1 段） | D17、D18 |

## 2. 共同修改：文本可拼接预测（21）

| 路径 | main 操作 | main 增删行 | GPUI 操作 | GPUI 增删行 | 文本预测 | 关联评审 |
| --- | --- | --- | --- | --- | --- | --- |
| `docs/development.md` | 修改 | +48 / −31 | 修改 | +89 / −2 | 文本可拼接；语义待核 | D29 |
| `package.json` | 修改 | +1 / −1 | 修改 | +2 / −1 | 文本可拼接；语义待核 | D28 |
| `src/main/agent/image-generation.ts` | 修改 | +22 / −9 | 修改 | +19 / −0 | 文本可拼接；语义待核 | D14、D15 |
| `src/main/agent/plan-mode.ts` | 修改 | +2 / −1 | 修改 | +3 / −11 | 文本可拼接；语义待核 | D09、D16 |
| `src/main/git.ts` | 修改 | +5 / −4 | 修改 | +54 / −9 | 文本可拼接；语义待核 | D17、D18 |
| `src/main/ipc/agent.ts` | 修改 | +1 / −2 | 修改 | +2 / −2 | 文本可拼接；语义待核 | D11、D22 |
| `src/main/process-exit.ts` | 修改 | +104 / −11 | 修改 | +3 / −2 | 文本可拼接；语义待核 | D01 |
| `tests/renderer/QueueAdmissionIntegration.test.tsx` | 修改 | +2 / −4 | 修改 | +5 / −0 | 文本可拼接；语义待核 | D02 |
| `tests/unit/agent-bridge-extension-ui.test.ts` | 修改 | +23 / −0 | 修改 | +50 / −6 | 文本可拼接；语义待核 | D01–D04、D10、D11 |
| `tests/unit/app-settings.test.ts` | 修改 | +66 / −72 | 修改 | +23 / −2 | 文本可拼接；语义待核 | D05 |
| `tests/unit/backend-start-ownership.test.ts` | 修改 | +21 / −6 | 修改 | +20 / −3 | 文本可拼接；语义待核 | D01 |
| `tests/unit/capability-bridge.test.ts` | 修改 | +74 / −2 | 修改 | +1 / −0 | 文本可拼接；语义待核 | D09、D16 |
| `tests/unit/git-service.test.ts` | 修改 | +4 / −3 | 修改 | +4 / −2 | 文本可拼接；语义待核 | D17、D18 |
| `tests/unit/provider-visibility.test.ts` | 修改 | +37 / −7 | 修改 | +26 / −5 | 文本可拼接；语义待核 | D05 |
| `tests/unit/question-settings-ipc.test.ts` | 修改 | +2 / −2 | 修改 | +0 / −1 | 文本可拼接；语义待核 | D05 |
| `tests/unit/question-settings-pending.test.ts` | 修改 | +16 / −1 | 修改 | +323 / −3 | 文本可拼接；语义待核 | D05 |
| `tests/unit/question-settings.test.ts` | 修改 | +5 / −0 | 修改 | +9 / −4 | 文本可拼接；语义待核 | D05 |
| `tests/unit/run-store.test.ts` | 修改 | +14 / −8 | 修改 | +1 / −0 | 文本可拼接；语义待核 | D29 |
| `tests/unit/session-organization.test.ts` | 修改 | +17 / −86 | 修改 | +18 / −3 | 文本可拼接；语义待核 | D11、D22 |
| `tests/unit/slash-command-bridge.test.ts` | 修改 | +51 / −7 | 修改 | +79 / −0 | 文本可拼接；语义待核 | D29 |
| `tests/unit/window-effects-settings.test.ts` | 修改 | +3 / −23 | 修改 | +4 / −2 | 文本可拼接；语义待核 | D29 |

## 3. main 单侧改动（178）

| 路径 | main 操作 | main 增删行 | GPUI 操作 | GPUI 增删行 | 文本预测 | 关联评审 |
| --- | --- | --- | --- | --- | --- | --- |
| `.gitattributes` | 新增 | +2 / −0 | — | — | main 单侧；联查消费者 | D28 |
| `.github/workflows/quality.yml` | 修改 | +44 / −4 | — | — | main 单侧；联查消费者 | D27 |
| `.github/workflows/release.yml` | 修改 | +1 / −7 | — | — | main 单侧；联查消费者 | D27 |
| `docs/coding-agent-platform.md` | 修改 | +22 / −7 | — | — | main 单侧；联查消费者 | D29 |
| `docs/computer-use-implementation.md` | 修改 | +38 / −38 | — | — | main 单侧；联查消费者 | D23–D26 |
| `docs/computer-use-maintenance.md` | 修改 | +14 / −8 | — | — | main 单侧；联查消费者 | D23–D26 |
| `docs/computer-use-plan.md` | 修改 | +19 / −19 | — | — | main 单侧；联查消费者 | D23–D26 |
| `docs/native-tool-receipt-lifecycle.md` | 新增 | +30 / −0 | — | — | main 单侧；联查消费者 | D04 |
| `docs/optimization-roadmap.md` | 修改 | +14 / −10 | — | — | main 单侧；联查消费者 | D29 |
| `native/computer-use/README.md` | 修改 | +61 / −31 | — | — | main 单侧；联查消费者 | D23–D26 |
| `native/computer-use/src/capture.rs` | 修改 | +17 / −334 | — | — | main 单侧；联查消费者 | D23–D26 |
| `native/computer-use/src/gpu_readback.rs` | 修改 | +71 / −29 | — | — | main 单侧；联查消费者 | D23–D26 |
| `native/computer-use/src/main.rs` | 修改 | +78 / −143 | — | — | main 单侧；联查消费者 | D23–D26 |
| `native/computer-use/src/pixels.rs` | 修改 | +58 / −37 | — | — | main 单侧；联查消费者 | D23–D26 |
| `native/computer-use/src/portal.rs` | 修改 | +123 / −30 | — | — | main 单侧；联查消费者 | D23–D26 |
| `native/computer-use/src/virtual_input.rs` | 修改 | +113 / −27 | — | — | main 单侧；联查消费者 | D23–D26 |
| `package-lock.json` | 修改 | +2 / −2 | — | — | main 单侧；联查消费者 | D28 |
| `scripts/install-local.sh` | 修改 | +0 / −3 | — | — | main 单侧；联查消费者 | D28 |
| `scripts/report-vitest-failures.mjs` | 新增 | +108 / −0 | — | — | main 单侧；联查消费者 | D27 |
| `scripts/ui-change-test.mjs` | 修改 | +3 / −44 | — | — | main 单侧；联查消费者 | D29 |
| `scripts/vitest-failure-reporter.mjs` | 新增 | +37 / −0 | — | — | main 单侧；联查消费者 | D27 |
| `src/main/agent/capability-policy.ts` | 修改 | +30 / −21 | — | — | main 单侧；联查消费者 | D09、D16 |
| `src/main/agent/capability-state.ts` | 修改 | +29 / −17 | — | — | main 单侧；联查消费者 | D09、D16 |
| `src/main/agent/codex-image-transport.ts` | 修改 | +99 / −142 | — | — | main 单侧；联查消费者 | D14、D15 |
| `src/main/agent/completed-tool-receipts.ts` | 新增 | +33 / −0 | — | — | main 单侧；联查消费者 | D04 |
| `src/main/agent/computer-use-bridge.ts` | 修改 | +144 / −39 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/main/agent/computer-use-model-gate.ts` | 修改 | +74 / −34 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/main/agent/computer-use.ts` | 修改 | +13 / −7 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/main/agent/generated-png-validation-receipt.ts` | 删除 | +0 / −59 | — | — | main 单侧；联查消费者 | D14、D15 |
| `src/main/agent/image-inputs.ts` | 修改 | +18 / −35 | — | — | main 单侧；联查消费者 | D14、D15 |
| `src/main/agent/mcp-status-bridge.ts` | 修改 | +7 / −7 | — | — | main 单侧；联查消费者 | D16 |
| `src/main/agent/mcp-status-observer.ts` | 修改 | +25 / −56 | — | — | main 单侧；联查消费者 | D16 |
| `src/main/agent/native-extensions.ts` | 修改 | +25 / −22 | — | — | main 单侧；联查消费者 | D09、D16 |
| `src/main/agent/session-discovery.ts` | 修改 | +46 / −27 | — | — | main 单侧；联查消费者 | D12 |
| `src/main/agent/session-list-cache.ts` | 修改 | +0 / −8 | — | — | main 单侧；联查消费者 | D12 |
| `src/main/agent/session-token-cache.ts` | 修改 | +13 / −15 | — | — | main 单侧；联查消费者 | D12 |
| `src/main/agent/session-token-total.ts` | 修改 | +49 / −33 | — | — | main 单侧；联查消费者 | D12 |
| `src/main/agent/slash-command-files.ts` | 修改 | +34 / −40 | — | — | main 单侧；联查消费者 | 保留原生差异；按所属域复核 |
| `src/main/agent/stop-for-history.ts` | 修改 | +3 / −0 | — | — | main 单侧；联查消费者 | 保留原生差异；按所属域复核 |
| `src/main/agent/subagent-session-observer.ts` | 修改 | +31 / −79 | — | — | main 单侧；联查消费者 | D10 |
| `src/main/agent/subagent-session-store.ts` | 修改 | +70 / −114 | — | — | main 单侧；联查消费者 | D10 |
| `src/main/agent/subagents.ts` | 修改 | +23 / −40 | — | — | main 单侧；联查消费者 | D10 |
| `src/main/agent/tool-receipt-archive.ts` | 新增 | +88 / −0 | — | — | main 单侧；联查消费者 | D04 |
| `src/main/browser-security.ts` | 修改 | +2 / −5 | — | — | main 单侧；联查消费者 | 保留原生差异；按所属域复核 |
| `src/main/capability-catalogue.ts` | 修改 | +14 / −22 | — | — | main 单侧；联查消费者 | D09、D16 |
| `src/main/computer-use/driver.ts` | 修改 | +6 / −3 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/main/computer-use/helper-client.ts` | 修改 | +9 / −9 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/main/computer-use/input-policy.ts` | 修改 | +4 / −17 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/main/computer-use/recovery-io.ts` | 修改 | +29 / −18 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/main/computer-use/recovery.ts` | 修改 | +7 / −49 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/main/computer-use/service.ts` | 修改 | +38 / −32 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/main/computer-use/wayland-driver.ts` | 修改 | +3 / −3 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/main/ipc/computer-use.ts` | 修改 | +36 / −42 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/main/ipc/usage.ts` | 修改 | +7 / −19 | — | — | main 单侧；联查消费者 | D13 |
| `src/main/ipc/window.ts` | 修改 | +21 / −28 | — | — | main 单侧；联查消费者 | 保留原生差异；按所属域复核 |
| `src/main/usage-ledger-store.ts` | 修改 | +78 / −89 | — | — | main 单侧；联查消费者 | D13 |
| `src/main/usage-ledger.ts` | 修改 | +87 / −115 | — | — | main 单侧；联查消费者 | D13 |
| `src/main/window-effects.ts` | 修改 | +15 / −8 | — | — | main 单侧；联查消费者 | 保留原生差异；按所属域复核 |
| `src/preload/index.ts` | 修改 | +0 / −1 | — | — | main 单侧；联查消费者 | D11、D22 |
| `src/renderer/src/App.tsx` | 修改 | +2 / −2 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/agent/reducer.ts` | 修改 | +34 / −21 | — | — | main 单侧；联查消费者 | D03 |
| `src/renderer/src/agent/timeline.ts` | 修改 | +50 / −6 | — | — | main 单侧；联查消费者 | D03 |
| `src/renderer/src/agent/types.ts` | 修改 | +3 / −0 | — | — | main 单侧；联查消费者 | D03 |
| `src/renderer/src/features/capabilities/McpStatusPage.tsx` | 修改 | +13 / −37 | — | — | main 单侧；联查消费者 | D09、D16 |
| `src/renderer/src/features/capabilities/PluginStoreModal.tsx` | 修改 | +1 / −1 | — | — | main 单侧；联查消费者 | D09、D16 |
| `src/renderer/src/features/common/ConfirmDialog.tsx` | 修改 | +12 / −46 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/features/common/TextInputDialog.tsx` | 修改 | +10 / −45 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/features/computer-use/ComputerUsePanel.tsx` | 修改 | +14 / −13 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/renderer/src/features/settings/CapabilitySettingsPage.tsx` | 修改 | +2 / −2 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/features/settings/QuestionSettings.tsx` | 修改 | +59 / −28 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/features/settings/SessionPage.tsx` | 修改 | +4 / −2 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/features/settings/SettingsModal.tsx` | 修改 | +15 / −49 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/features/settings/SubagentSettings.tsx` | 修改 | +40 / −34 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/hooks/agent/useAgentHistory.ts` | 修改 | +4 / −2 | — | — | main 单侧；联查消费者 | D03 |
| `src/renderer/src/hooks/agent/useAgentSessionActions.ts` | 修改 | +7 / −3 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/hooks/agent/useAgentSettingsActions.ts` | 修改 | +15 / −4 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/hooks/useAgent.ts` | 修改 | +22 / −0 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/hooks/useComputerUse.ts` | 修改 | +24 / −14 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/hooks/useModalLifecycle.ts` | 新增 | +82 / −0 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/hooks/useSessionOrganization.ts` | 修改 | +20 / −4 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/renderer/src/utils/dialogFocus.ts` | 修改 | +26 / −6 | — | — | main 单侧；联查消费者 | D21（按相关共享域联动） |
| `src/shared/capabilities.ts` | 新增 | +2 / −0 | — | — | main 单侧；联查消费者 | D09、D16 |
| `src/shared/computer-use-agent.ts` | 修改 | +1 / −13 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/shared/computer-use-diagnostics.ts` | 修改 | +5 / −7 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/shared/computer-use.ts` | 修改 | +47 / −21 | — | — | main 单侧；联查消费者 | D23–D26 |
| `src/shared/ipc.ts` | 修改 | +0 / −1 | — | — | main 单侧；联查消费者 | D11、D22 |
| `src/shared/mcp.ts` | 修改 | +0 / −11 | — | — | main 单侧；联查消费者 | D16 |
| `src/shared/pion-api.ts` | 修改 | +3 / −5 | — | — | main 单侧；联查消费者 | D11、D22 |
| `src/shared/release-notes.ts` | 修改 | +16 / −0 | — | — | main 单侧；联查消费者 | D28 |
| `src/shared/session-organization.ts` | 修改 | +65 / −53 | — | — | main 单侧；联查消费者 | D11、D22 |
| `src/shared/subagent-sessions.ts` | 修改 | +0 / −9 | — | — | main 单侧；联查消费者 | D10 |
| `src/shared/workflows.ts` | 修改 | +2 / −0 | — | — | main 单侧；联查消费者 | D17、D18 |
| `tests/coverage/all.test.tsx` | 删除 | +0 / −126 | — | — | main 单侧；联查消费者 | D29 |
| `tests/fixtures/usage-ledger-directory-io.ts` | 新增 | +36 / −0 | — | — | main 单侧；联查消费者 | D13 |
| `tests/renderer/CapabilitySettingsPage.test.tsx` | 修改 | +2 / −1 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/ComputerUsePanel.test.tsx` | 修改 | +47 / −38 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/McpStatusPage.test.tsx` | 修改 | +30 / −124 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/QuestionSettings.test.tsx` | 修改 | +93 / −1 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/ReleaseNotes.test.tsx` | 修改 | +2 / −2 | — | — | main 单侧；联查消费者 | D28 |
| `tests/renderer/SettingsModal.test.tsx` | 修改 | +16 / −107 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/SettingsNavigation.test.tsx` | 修改 | +60 / −47 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/SubagentSettings.test.tsx` | 修改 | +65 / −4 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/TextInputDialog.test.tsx` | 新增 | +122 / −0 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/runRecoveryBannerVisibility.test.tsx` | 删除 | +0 / −19 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/screenTextReveal.test.tsx` | 修改 | +1 / −1 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/selectionIntentIntegration.test.tsx` | 修改 | +114 / −12 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/sessionActionOwnership.test.tsx` | 修改 | +30 / −5 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/slashCommandActions.test.tsx` | 修改 | +1 / −3 | — | — | main 单侧；联查消费者 | D29 |
| `tests/renderer/useComputerUse.test.tsx` | 修改 | +103 / −19 | — | — | main 单侧；联查消费者 | D29 |
| `tests/unit/agent-bridge-branch-delete.test.ts` | 修改 | +30 / −16 | — | — | main 单侧；联查消费者 | D01–D04、D10、D11 |
| `tests/unit/agent-bridge-history.test.ts` | 修改 | +69 / −1 | — | — | main 单侧；联查消费者 | D01–D04、D10、D11 |
| `tests/unit/agent-bridge-provider-auth.test.ts` | 修改 | +53 / −12 | — | — | main 单侧；联查消费者 | D01–D04、D10、D11 |
| `tests/unit/agent-bridge-start-lifecycle.test.ts` | 新增 | +103 / −0 | — | — | main 单侧；联查消费者 | D01 |
| `tests/unit/agent-error-state.test.ts` | 修改 | +97 / −1 | — | — | main 单侧；联查消费者 | D01–D04、D10、D11 |
| `tests/unit/app-settings-schema.test.ts` | 新增 | +36 / −0 | — | — | main 单侧；联查消费者 | D05 |
| `tests/unit/application-shutdown.test.ts` | 新增 | +313 / −0 | — | — | main 单侧；联查消费者 | D01 |
| `tests/unit/atomic-json-file.test.ts` | 新增 | +64 / −0 | — | — | main 单侧；联查消费者 | D06 |
| `tests/unit/browser-security.test.ts` | 修改 | +12 / −9 | — | — | main 单侧；联查消费者 | D29 |
| `tests/unit/capability-catalogue.test.ts` | 修改 | +32 / −5 | — | — | main 单侧；联查消费者 | D09、D16 |
| `tests/unit/capability-policy.test.ts` | 修改 | +55 / −10 | — | — | main 单侧；联查消费者 | D09、D16 |
| `tests/unit/capability-state.test.ts` | 新增 | +54 / −0 | — | — | main 单侧；联查消费者 | D09、D16 |
| `tests/unit/codex-image-transport.test.ts` | 修改 | +106 / −221 | — | — | main 单侧；联查消费者 | D14、D15 |
| `tests/unit/command-runner.test.ts` | 新增 | +129 / −0 | — | — | main 单侧；联查消费者 | D17 |
| `tests/unit/completed-tool-receipts.test.ts` | 新增 | +84 / −0 | — | — | main 单侧；联查消费者 | D04 |
| `tests/unit/computer-use-agent-bridge.test.ts` | 修改 | +89 / −18 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-agent-tools.test.ts` | 修改 | +49 / −15 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-agent.test.ts` | 修改 | +43 / −108 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-contract.test.ts` | 修改 | +33 / −44 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-coordination.test.ts` | 修改 | +13 / −2 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-document.test.ts` | 修改 | +8 / −4 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-helper.test.ts` | 修改 | +111 / −170 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-input-policy.test.ts` | 修改 | +4 / −12 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-ipc.test.ts` | 修改 | +22 / −18 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-maintenance-cli.test.ts` | 修改 | +8 / −0 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-model-gate.test.ts` | 修改 | +120 / −164 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-recovery-io.test.ts` | 修改 | +86 / −4 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-recovery.test.ts` | 修改 | +2 / −58 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/computer-use-service.test.ts` | 修改 | +136 / −146 | — | — | main 单侧；联查消费者 | D23–D26 |
| `tests/unit/git-process.test.ts` | 修改 | +8 / −1 | — | — | main 单侧；联查消费者 | D17、D18 |
| `tests/unit/image-generation.test.ts` | 修改 | +31 / −194 | — | — | main 单侧；联查消费者 | D14、D15 |
| `tests/unit/image-inputs.test.ts` | 修改 | +66 / −282 | — | — | main 单侧；联查消费者 | D14、D15 |
| `tests/unit/install-local-contract.test.ts` | 修改 | +3 / −55 | — | — | main 单侧；联查消费者 | D28 |
| `tests/unit/ipc-registration.test.ts` | 修改 | +186 / −827 | — | — | main 单侧；联查消费者 | D29 |
| `tests/unit/mcp-status-bridge.test.ts` | 修改 | +21 / −72 | — | — | main 单侧；联查消费者 | D16 |
| `tests/unit/mcp-status-observer.test.ts` | 修改 | +149 / −636 | — | — | main 单侧；联查消费者 | D16 |
| `tests/unit/mcp-status.test.ts` | 修改 | +84 / −391 | — | — | main 单侧；联查消费者 | D16 |
| `tests/unit/native-extensions.test.ts` | 修改 | +81 / −17 | — | — | main 单侧；联查消费者 | D09、D16 |
| `tests/unit/plan-mode.test.ts` | 修改 | +12 / −33 | — | — | main 单侧；联查消费者 | D09、D16 |
| `tests/unit/plugin-manager.test.ts` | 修改 | +112 / −0 | — | — | main 单侧；联查消费者 | D19 |
| `tests/unit/png-validation.test.ts` | 修改 | +19 / −267 | — | — | main 单侧；联查消费者 | D14、D15 |
| `tests/unit/provider-auth.test.ts` | 修改 | +43 / −88 | — | — | main 单侧；联查消费者 | D30 |
| `tests/unit/provider-visibility-bridge.test.ts` | 修改 | +44 / −27 | — | — | main 单侧；联查消费者 | D05 |
| `tests/unit/release-failure-summary.test.ts` | 新增 | +106 / −0 | — | — | main 单侧；联查消费者 | D27 |
| `tests/unit/release-workflow-contract.test.ts` | 修改 | +29 / −86 | — | — | main 单侧；联查消费者 | D17、D18 |
| `tests/unit/runtime-host.test.ts` | 修改 | +58 / −4 | — | — | main 单侧；联查消费者 | D09、D16 |
| `tests/unit/session-discovery.test.ts` | 修改 | +79 / −119 | — | — | main 单侧；联查消费者 | D12 |
| `tests/unit/session-list-cache.test.ts` | 修改 | +20 / −18 | — | — | main 单侧；联查消费者 | D12 |
| `tests/unit/session-organization-store.test.ts` | 新增 | +32 / −0 | — | — | main 单侧；联查消费者 | D11、D22 |
| `tests/unit/session-restore-identity.test.ts` | 修改 | +118 / −1 | — | — | main 单侧；联查消费者 | D01–D04、D10、D11 |
| `tests/unit/session-token-cache.test.ts` | 修改 | +69 / −73 | — | — | main 单侧；联查消费者 | D12 |
| `tests/unit/session-token-total.test.ts` | 修改 | +30 / −24 | — | — | main 单侧；联查消费者 | D12 |
| `tests/unit/slash-command-files.test.ts` | 修改 | +247 / −69 | — | — | main 单侧；联查消费者 | D29 |
| `tests/unit/stop-for-history.test.ts` | 修改 | +185 / −18 | — | — | main 单侧；联查消费者 | D29 |
| `tests/unit/subagent-session-bridge.test.ts` | 修改 | +107 / −116 | — | — | main 单侧；联查消费者 | D10 |
| `tests/unit/subagent-session-observer.test.ts` | 修改 | +74 / −146 | — | — | main 单侧；联查消费者 | D10 |
| `tests/unit/subagent-session-store.test.ts` | 修改 | +202 / −542 | — | — | main 单侧；联查消费者 | D10 |
| `tests/unit/subagents-bridge.test.ts` | 修改 | +92 / −0 | — | — | main 单侧；联查消费者 | D10 |
| `tests/unit/subagents.test.ts` | 修改 | +90 / −121 | — | — | main 单侧；联查消费者 | D10 |
| `tests/unit/terminal-service.test.ts` | 修改 | +129 / −9 | — | — | main 单侧；联查消费者 | D20 |
| `tests/unit/tool-receipt-archive.test.ts` | 新增 | +138 / −0 | — | — | main 单侧；联查消费者 | D04 |
| `tests/unit/usage-ipc.test.ts` | 修改 | +45 / −63 | — | — | main 单侧；联查消费者 | D29 |
| `tests/unit/usage-ledger-bridge.test.ts` | 修改 | +47 / −18 | — | — | main 单侧；联查消费者 | D13 |
| `tests/unit/usage-ledger-period.test.ts` | 修改 | +13 / −1 | — | — | main 单侧；联查消费者 | D13 |
| `tests/unit/usage-ledger-unlimited.test.ts` | 修改 | +203 / −23 | — | — | main 单侧；联查消费者 | D13 |
| `tests/unit/usage-ledger.test.ts` | 修改 | +89 / −22 | — | — | main 单侧；联查消费者 | D13 |
| `tests/unit/window-effects.test.ts` | 修改 | +61 / −3 | — | — | main 单侧；联查消费者 | D29 |
| `tests/unit/window-ipc.test.ts` | 新增 | +81 / −0 | — | — | main 单侧；联查消费者 | D29 |
| `tests/unit/worktree-location.test.ts` | 修改 | +19 / −2 | — | — | main 单侧；联查消费者 | D29 |

## 4. GPUI 单侧改动：同步保留清单（384）

这些路径在 main 相对 base 的变更清单之外；保留原生实现，按相关共享接口改动继续适配。旧源码证据及 P0–P4/G4 的阶段边界分别保留。

| 路径 | GPUI 操作 | GPUI 增删行 | 处置 |
| --- | --- | --- | --- |
| `.gitignore` | 修改 | +3 / −0 | 保留；保留原生差异；按所属域复核 |
| `README.md` | 修改 | +9 / −1 | 保留；保留原生差异；按所属域复核 |
| `dev.sh` | 修改 | +42 / −3 | 保留；D28 |
| `docs/gpui-migration-plan.md` | 新增 | +507 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-api-inventory.md` | 新增 | +225 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-asset-probe-evidence.md` | 新增 | +31 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-baseline.md` | 新增 | +75 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-decision-record.md` | 新增 | +48 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-feature-matrix.md` | 新增 | +63 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-fixture-evidence.md` | 新增 | +31 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-interaction-design.md` | 新增 | +60 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-license-asset-audit.md` | 新增 | +71 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-license-evidence.md` | 新增 | +159 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-license-followup.md` | 新增 | +43 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-license-inventory.md` | 新增 | +28 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-license-linux-evidence2.md` | 新增 | +34 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-license-linux-followup.md` | 新增 | +46 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-license-missing.md` | 新增 | +61 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-license-node-audit.md` | 新增 | +42 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-license-package-audit.md` | 新增 | +98 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-license-resolution.md` | 新增 | +56 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-license-review.md` | 新增 | +66 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-license-terminal-audit.md` | 新增 | +66 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-macos-evidence.md` | 新增 | +57 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-node-design.md` | 新增 | +59 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-paths.md` | 新增 | +21 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-performance-targets.md` | 新增 | +78 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-probe-evidence.md` | 新增 | +80 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-protocol-decision.md` | 新增 | +57 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-protocol.md` | 新增 | +89 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-selections.md` | 新增 | +67 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-startup-state-probe.md` | 新增 | +33 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-terminal-license-evidence.md` | 新增 | +54 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-terminal-probe-evidence.md` | 新增 | +48 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-terminal-replay-evidence.md` | 新增 | +26 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-wayland-decision.md` | 新增 | +69 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-wayland-probe-update.md` | 新增 | +31 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-wayland-startup.md` | 新增 | +63 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p0-wayland.md` | 新增 | +39 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p1-profile-sidecar-evidence.md` | 新增 | +52 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p2-ui-shell.md` | 新增 | +61 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p3-chat-slice.md` | 新增 | +52 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p3-conversation.md` | 新增 | +115 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p3-g3-acceptance.md` | 新增 | +65 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p3-history-browser.md` | 新增 | +80 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p3-readonly-pipe.md` | 新增 | +74 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p4-business-workbench.md` | 新增 | +124 / −0 | 保留；GPUI 原阶段保留 |
| `docs/gpui-p4-final-matrix.md` | 新增 | +129 / −0 | 保留；GPUI 原阶段保留 |
| `electron-builder.yml` | 修改 | +2 / −0 | 保留；D28 |
| `electron.vite.config.ts` | 修改 | +6 / −2 | 保留；D28 |
| `native/gpui/.gitignore` | 新增 | +2 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/Cargo.lock` | 新增 | +7033 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/Cargo.toml` | 新增 | +34 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/fixtures/controls-synthetic.png` | 新增 | +- / −- | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/fixtures/terminal-replay.vt` | 新增 | +11 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/rust-toolchain.toml` | 新增 | +3 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/agent_client.rs` | 新增 | +513 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/agent_wire.rs` | 新增 | +746 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/attachment_panel.rs` | 新增 | +556 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/bin/p3-conversation-probe.rs` | 新增 | +352 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/bin/p3-history-probe.rs` | 新增 | +283 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/bin/p3-readonly-probe.rs` | 新增 | +53 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/business_wire.rs` | 新增 | +57 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/business_wire_tests.rs` | 新增 | +76 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/business_workbench.rs` | 新增 | +222 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/chat_fixture.rs` | 新增 | +159 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/chat_lab.rs` | 新增 | +168 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/chat_state.rs` | 新增 | +501 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/child_session_view.rs` | 新增 | +110 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/composer.rs` | 新增 | +119 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/controls_lab.rs` | 新增 | +424 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/conversation_pane.rs` | 新增 | +1386 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/conversation_state.rs` | 新增 | +313 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/conversation_time.rs` | 新增 | +102 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/draft_persistence.rs` | 新增 | +256 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/generated_image_panel.rs` | 新增 | +223 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/gpu_diagnostics.rs` | 新增 | +35 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/history_browser.rs` | 新增 | +472 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/history_index.rs` | 新增 | +234 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/history_navigator.rs` | 新增 | +251 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/history_pane.rs` | 新增 | +1669 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/history_projection.rs` | 新增 | +652 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/image_preview.rs` | 新增 | +400 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/image_reference.rs` | 新增 | +70 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/interaction_panel.rs` | 新增 | +356 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/jpeg_preview_worker.rs` | 新增 | +872 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/lab_content.rs` | 新增 | +378 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/lib.rs` | 新增 | +18 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/live_projection.rs` | 新增 | +714 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/main.rs` | 新增 | +246 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/native_clipboard.rs` | 新增 | +218 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/native_command_intent.rs` | 新增 | +124 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/native_markdown_blocks.rs` | 新增 | +232 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/native_markdown_reveal.rs` | 新增 | +368 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/p4_auth.rs` | 新增 | +282 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/p4_auth_tests.rs` | 新增 | +120 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/p4_capabilities.rs` | 新增 | +349 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/p4_commands.rs` | 新增 | +140 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/p4_git.rs` | 新增 | +297 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/p4_models.rs` | 新增 | +372 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/p4_sessions.rs` | 新增 | +640 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/p4_tasks.rs` | 新增 | +294 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/p4_tasks_tests.rs` | 新增 | +22 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/p4_usage.rs` | 新增 | +274 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/p4_workflows.rs` | 新增 | +345 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/pending_navigation.rs` | 新增 | +179 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/project_image_picker.rs` | 新增 | +178 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/queue_panel.rs` | 新增 | +540 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/read_only_owner.rs` | 新增 | +336 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/read_only_view.rs` | 新增 | +1243 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/reference_panel.rs` | 新增 | +546 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/remote_resource_panel.rs` | 新增 | +204 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/selection.rs` | 新增 | +10 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/session_drag.rs` | 新增 | +183 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/shell.rs` | 新增 | +426 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/shell_layout.rs` | 新增 | +42 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/sidecar.rs` | 新增 | +100 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/terminal_lab.rs` | 新增 | +267 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/theme.rs` | 新增 | +105 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/visual.rs` | 新增 | +38 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/src/workspace_conversation.rs` | 新增 | +466 / −0 | 保留；原生保留；D03 等消费者适配 |
| `native/gpui/tests/readonly_lifecycle.rs` | 新增 | +177 / −0 | 保留；原生保留；D03 等消费者适配 |
| `patches/README.md` | 新增 | +9 / −0 | 保留；D28 |
| `patches/pi-coding-agent-1.4.0-node-executable.patch` | 新增 | +66 / −0 | 保留；D28 |
| `scripts/apply-sdk-patches.mjs` | 新增 | +50 / −0 | 保留；D28 |
| `scripts/dev-native.mjs` | 新增 | +50 / −0 | 保留；D28 |
| `scripts/native-dev-runtime.mjs` | 新增 | +52 / −0 | 保留；D28 |
| `scripts/node-runtime-before-pack.mjs` | 新增 | +46 / −0 | 保留；D28 |
| `scripts/prepare-node-runtime.mjs` | 新增 | +80 / −0 | 保留；D28 |
| `src/host/agent-host.ts` | 新增 | +29 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/agent-pipe.ts` | 新增 | +135 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/agent-read-only.ts` | 新增 | +23 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/agent-runtime.ts` | 新增 | +58 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/agent-sdk-paths.ts` | 新增 | +17 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/agent-service.ts` | 新增 | +829 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/agent-sidecar-options.ts` | 新增 | +27 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/agent-sidecar.ts` | 新增 | +18 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/connection-owner.ts` | 新增 | +31 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/dev-sidecar.mjs` | 新增 | +73 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/event-sink.ts` | 新增 | +5 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/frame-codec.ts` | 新增 | +123 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-attachment-preview-codec.ts` | 新增 | +134 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-attachment-preview.ts` | 新增 | +90 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-attachments.ts` | 新增 | +281 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-business-types.ts` | 新增 | +21 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-business.ts` | 新增 | +139 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-clipboard.ts` | 新增 | +141 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-conversation.ts` | 新增 | +341 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-display-payload.ts` | 新增 | +167 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-draft-service.ts` | 新增 | +296 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-draft-store.ts` | 新增 | +302 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-generated-image-service.ts` | 新增 | +169 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-generated-images.ts` | 新增 | +118 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-history-reader.ts` | 新增 | +408 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-jpeg-preview-worker.ts` | 新增 | +126 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-model-catalog.ts` | 新增 | +233 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-auth-source.ts` | 新增 | +89 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-auth.ts` | 新增 | +220 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-capabilities.ts` | 新增 | +111 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-command-source.ts` | 新增 | +72 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-commands.ts` | 新增 | +188 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-destinations.ts` | 新增 | +51 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-git-source.ts` | 新增 | +534 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-git.ts` | 新增 | +181 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-models.ts` | 新增 | +263 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-session-effects.ts` | 新增 | +111 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-session-source.ts` | 新增 | +300 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-sessions.ts` | 新增 | +180 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-tasks.ts` | 新增 | +117 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-usage.ts` | 新增 | +107 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-workflows.ts` | 新增 | +165 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-worktree-helper.ts` | 新增 | +215 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-worktree-source.ts` | 新增 | +79 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-p4-worktrees.ts` | 新增 | +47 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-queue.ts` | 新增 | +110 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-reading-store.ts` | 新增 | +157 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-references.ts` | 新增 | +171 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-remote-resources.ts` | 新增 | +283 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-system-url.ts` | 新增 | +63 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-text-references.ts` | 新增 | +277 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/native-workspace.ts` | 新增 | +95 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/node-runtime-paths.ts` | 新增 | +29 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/policy-client.ts` | 新增 | +26 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/policy-pipe.ts` | 新增 | +349 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/profile-paths.ts` | 新增 | +32 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/profile-pipe.ts` | 新增 | +106 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/profile-service.ts` | 新增 | +48 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/profile-settings.ts` | 新增 | +20 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/profile-sidecar.ts` | 新增 | +19 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/host/profile-writer.ts` | 新增 | +96 / −0 | 保留；原生保留；按 D01–D30 联查消费者 |
| `src/main/agent/ask-user.ts` | 修改 | +9 / −3 | 保留；保留原生差异；按所属域复核 |
| `src/main/agent/conversation-timing.ts` | 修改 | +7 / −5 | 保留；保留原生差异；按所属域复核 |
| `src/main/agent/live-session-state.ts` | 修改 | +138 / −10 | 保留；保留原生差异；按所属域复核 |
| `src/main/agent/message-display-source.ts` | 新增 | +11 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/main/agent/message-identities.ts` | 新增 | +192 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/main/agent/native-task-receipts.ts` | 新增 | +96 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/main/agent/permission-runtime.ts` | 新增 | +181 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/main/agent/provider-auth-ui.ts` | 修改 | +47 / −4 | 保留；D30 |
| `src/main/agent/session-publication.ts` | 新增 | +205 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/main/agent/task-planning.ts` | 修改 | +108 / −27 | 保留；保留原生差异；按所属域复核 |
| `src/main/git-service.ts` | 修改 | +135 / −32 | 保留；D17、D18 |
| `src/main/git/branch-delete.ts` | 修改 | +19 / −3 | 保留；D17、D18 |
| `src/main/git/commit-tree.ts` | 修改 | +14 / −3 | 保留；D17、D18 |
| `src/main/git/process.ts` | 修改 | +15 / −0 | 保留；D17、D18 |
| `src/main/projects.ts` | 修改 | +19 / −4 | 保留；保留原生差异；按所属域复核 |
| `src/main/run-store.ts` | 修改 | +123 / −25 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/agent.ts` | 新增 | +187 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/handshake.ts` | 新增 | +159 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-attachment-preview.ts` | 新增 | +23 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-attachments.ts` | 新增 | +42 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-business.ts` | 新增 | +53 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-clipboard.ts` | 新增 | +66 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-conversation.ts` | 新增 | +80 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-drafts.ts` | 新增 | +64 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-history.ts` | 新增 | +85 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-p4-auth.ts` | 新增 | +26 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-p4-capabilities.ts` | 新增 | +67 / −0 | 保留；D09、D16 |
| `src/shared/desktop-protocol/native-p4-commands.ts` | 新增 | +82 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-p4-git.ts` | 新增 | +107 / −0 | 保留；D17、D18 |
| `src/shared/desktop-protocol/native-p4-models.ts` | 新增 | +117 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-p4-sessions.ts` | 新增 | +128 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-p4-tasks.ts` | 新增 | +77 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-p4-usage.ts` | 新增 | +32 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-p4-workflows.ts` | 新增 | +71 / −0 | 保留；D17、D18 |
| `src/shared/desktop-protocol/native-queue.ts` | 新增 | +90 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-reading.ts` | 新增 | +107 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-references.ts` | 新增 | +40 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-remote-resources.ts` | 新增 | +39 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-text-references.ts` | 新增 | +46 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/native-workspace.ts` | 新增 | +52 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/policy-runtime.ts` | 新增 | +74 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/desktop-protocol/profile.ts` | 新增 | +41 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/message-identities.ts` | 新增 | +31 / −0 | 保留；保留原生差异；按所属域复核 |
| `src/shared/native-generated-images.ts` | 新增 | +23 / −0 | 保留；D14、D15 |
| `src/shared/types.ts` | 修改 | +11 / −0 | 保留；保留原生差异；按所属域复核 |
| `tests/fixtures/gpui-p0-content.json` | 新增 | +105 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-dock-layout.json` | 新增 | +195 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-probe/Cargo.lock` | 新增 | +8240 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-probe/Cargo.toml` | 新增 | +11 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-probe/inventory_licenses.py` | 新增 | +185 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-probe/license-files.json` | 新增 | +72336 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-probe/licenses-linux.json` | 新增 | +4072 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-probe/licenses-macos-arm64.json` | 新增 | +3255 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-probe/licenses-macos-x64.json` | 新增 | +3263 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-probe/licenses-windows.json` | 新增 | +3207 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-probe/src/asset_probe.rs` | 新增 | +70 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-probe/src/main.rs` | 新增 | +32 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-probe/src/startup_state.rs` | 新增 | +215 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-stream.json` | 新增 | +90 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-terminal-probe/Cargo.lock` | 新增 | +8338 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-terminal-probe/Cargo.toml` | 新增 | +15 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-terminal-probe/licenses-summary.json` | 新增 | +16475 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-terminal-probe/src/main.rs` | 新增 | +153 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/gpui-p0-terminal.json` | 新增 | +71 / −0 | 保留；GPUI 原阶段保留 |
| `tests/fixtures/p1-agent-provider.ts` | 新增 | +21 / −0 | 保留；D29 |
| `tests/fixtures/p1-agent-runtime.ts` | 新增 | +51 / −0 | 保留；D29 |
| `tests/fixtures/p3-agent-provider.ts` | 新增 | +80 / −0 | 保留；D29 |
| `tests/fixtures/p3-agent-runtime.ts` | 新增 | +74 / −0 | 保留；D29 |
| `tests/fixtures/p3-readonly-fault-peer.mjs` | 新增 | +155 / −0 | 保留；D29 |
| `tests/native/dev-launcher.test.mjs` | 新增 | +90 / −0 | 保留；D29 |
| `tests/native/dev-sidecar.test.mjs` | 新增 | +73 / −0 | 保留；D29 |
| `tests/native/native-dev-runtime.test.mjs` | 新增 | +62 / −0 | 保留；D29 |
| `tests/native/node-runtime-artifact.test.mjs` | 新增 | +43 / −0 | 保留；D29 |
| `tests/native/node-runtime-packaging.test.mjs` | 新增 | +83 / −0 | 保留；D29 |
| `tests/unit/agent-bridge-notifications.test.ts` | 修改 | +28 / −27 | 保留；D01–D04、D10、D11 |
| `tests/unit/agent-bridge-policy-pipe.test.ts` | 新增 | +195 / −0 | 保留；D01–D04、D10、D11 |
| `tests/unit/agent-bridge-session-fork-persistence.test.ts` | 新增 | +400 / −0 | 保留；D01–D04、D10、D11 |
| `tests/unit/agent-bridge-shutdown.test.ts` | 新增 | +79 / −0 | 保留；D01–D04、D10、D11 |
| `tests/unit/agent-host-boundary.test.ts` | 新增 | +59 / −0 | 保留；D29 |
| `tests/unit/agent-sdk-host.test.ts` | 新增 | +69 / −0 | 保留；D29 |
| `tests/unit/app-settings-usage-preference.test.ts` | 新增 | +164 / −0 | 保留；D05 |
| `tests/unit/branch-delete.test.ts` | 修改 | +23 / −2 | 保留；D29 |
| `tests/unit/command-runner-lifecycle.test.ts` | 新增 | +170 / −0 | 保留；D17 |
| `tests/unit/desktop-handshake.test.ts` | 新增 | +79 / −0 | 保留；D29 |
| `tests/unit/fixed-node-plugin.test.ts` | 新增 | +43 / −0 | 保留；D19 |
| `tests/unit/fixed-node-workflow.test.ts` | 新增 | +97 / −0 | 保留；D17、D18 |
| `tests/unit/git-commit-tree.test.ts` | 修改 | +19 / −0 | 保留；D17、D18 |
| `tests/unit/git-service-shutdown.test.ts` | 新增 | +123 / −0 | 保留；D17、D18 |
| `tests/unit/host-agent-history.test.ts` | 新增 | +131 / −0 | 保留；D29 |
| `tests/unit/host-agent-pipe-readonly.test.ts` | 新增 | +27 / −0 | 保留；D29 |
| `tests/unit/host-agent-pipe.test.ts` | 新增 | +324 / −0 | 保留；D29 |
| `tests/unit/host-agent-service-p4.test.ts` | 新增 | +288 / −0 | 保留；D29 |
| `tests/unit/host-agent-service-readonly.test.ts` | 新增 | +43 / −0 | 保留；D29 |
| `tests/unit/host-agent-service.test.ts` | 新增 | +349 / −0 | 保留；D29 |
| `tests/unit/host-agent-sidecar-options.test.ts` | 新增 | +72 / −0 | 保留；D29 |
| `tests/unit/host-agent-sidecar-process.test.ts` | 新增 | +169 / −0 | 保留；D29 |
| `tests/unit/host-application-shutdown.test.ts` | 新增 | +277 / −0 | 保留；D01 |
| `tests/unit/host-connection-owner.test.ts` | 新增 | +33 / −0 | 保留；D29 |
| `tests/unit/host-event-sink.test.ts` | 新增 | +71 / −0 | 保留；D29 |
| `tests/unit/host-frame-codec.test.ts` | 新增 | +152 / −0 | 保留；D29 |
| `tests/unit/host-node-runtime.test.ts` | 新增 | +104 / −0 | 保留；D29 |
| `tests/unit/host-policy-pipe.test.ts` | 新增 | +280 / −0 | 保留；D07、D08 |
| `tests/unit/host-profile-paths.test.ts` | 新增 | +53 / −0 | 保留；D29 |
| `tests/unit/host-profile-pipe.test.ts` | 新增 | +139 / −0 | 保留；D29 |
| `tests/unit/host-profile-service.test.ts` | 新增 | +68 / −0 | 保留；D29 |
| `tests/unit/host-profile-settings.test.ts` | 新增 | +86 / −0 | 保留；D29 |
| `tests/unit/host-profile-sidecar-process.test.ts` | 新增 | +64 / −0 | 保留；D29 |
| `tests/unit/host-profile-writer.test.ts` | 新增 | +55 / −0 | 保留；D29 |
| `tests/unit/host-workflow-sdk-process.test.ts` | 新增 | +90 / −0 | 保留；D17、D18 |
| `tests/unit/live-session-state.test.ts` | 修改 | +158 / −0 | 保留；D29 |
| `tests/unit/message-identities.test.ts` | 新增 | +244 / −0 | 保留；D29 |
| `tests/unit/native-attachment-preview.test.ts` | 新增 | +166 / −0 | 保留；D29 |
| `tests/unit/native-attachments.test.ts` | 新增 | +196 / −0 | 保留；D29 |
| `tests/unit/native-business-cancel-lanes.test.ts` | 新增 | +103 / −0 | 保留；D29 |
| `tests/unit/native-business.test.ts` | 新增 | +100 / −0 | 保留；D29 |
| `tests/unit/native-clipboard-central.test.ts` | 新增 | +98 / −0 | 保留；D29 |
| `tests/unit/native-clipboard.test.ts` | 新增 | +122 / −0 | 保留；D29 |
| `tests/unit/native-conversation-command-hook.test.ts` | 新增 | +66 / −0 | 保留；D29 |
| `tests/unit/native-conversation-prepare.test.ts` | 新增 | +151 / −0 | 保留；D29 |
| `tests/unit/native-conversation.test.ts` | 新增 | +577 / −0 | 保留；D29 |
| `tests/unit/native-display-payload.test.ts` | 新增 | +191 / −0 | 保留；D29 |
| `tests/unit/native-draft-service.test.ts` | 新增 | +347 / −0 | 保留；D29 |
| `tests/unit/native-draft-store.test.ts` | 新增 | +184 / −0 | 保留；D29 |
| `tests/unit/native-existing-backend.test.ts` | 新增 | +200 / −0 | 保留；D29 |
| `tests/unit/native-extension-paths.test.ts` | 新增 | +28 / −0 | 保留；D29 |
| `tests/unit/native-generated-image-policy-transfer.test.ts` | 新增 | +79 / −0 | 保留；D14、D15 |
| `tests/unit/native-generated-image-service.test.ts` | 新增 | +131 / −0 | 保留；D14、D15 |
| `tests/unit/native-generated-images.test.ts` | 新增 | +53 / −0 | 保留；D14、D15 |
| `tests/unit/native-history-protocol.test.ts` | 新增 | +77 / −0 | 保留；D29 |
| `tests/unit/native-history-reader.test.ts` | 新增 | +527 / −0 | 保留；D29 |
| `tests/unit/native-jpeg-preview-composition-source.test.ts` | 新增 | +50 / −0 | 保留；D29 |
| `tests/unit/native-jpeg-preview-paths.test.ts` | 新增 | +21 / −0 | 保留；D29 |
| `tests/unit/native-jpeg-preview-worker.test.ts` | 新增 | +93 / −0 | 保留；D29 |
| `tests/unit/native-message-identity-scope.test.ts` | 新增 | +150 / −0 | 保留；D29 |
| `tests/unit/native-model-catalog-paths.test.ts` | 新增 | +72 / −0 | 保留；D29 |
| `tests/unit/native-model-catalog.test.ts` | 新增 | +90 / −0 | 保留；D29 |
| `tests/unit/native-node-static-followup.test.ts` | 新增 | +49 / −0 | 保留；D29 |
| `tests/unit/native-p4-auth-source.test.ts` | 新增 | +139 / −0 | 保留；D29 |
| `tests/unit/native-p4-auth.test.ts` | 新增 | +103 / −0 | 保留；D29 |
| `tests/unit/native-p4-capabilities.test.ts` | 新增 | +170 / −0 | 保留；D09、D16 |
| `tests/unit/native-p4-command-input.test.ts` | 新增 | +63 / −0 | 保留；D29 |
| `tests/unit/native-p4-command-source.test.ts` | 新增 | +151 / −0 | 保留；D29 |
| `tests/unit/native-p4-commands-navigation.test.ts` | 新增 | +95 / −0 | 保留；D29 |
| `tests/unit/native-p4-commands.test.ts` | 新增 | +145 / −0 | 保留；D29 |
| `tests/unit/native-p4-discard-transaction.test.ts` | 新增 | +61 / −0 | 保留；D29 |
| `tests/unit/native-p4-git-guard.test.ts` | 新增 | +27 / −0 | 保留；D17、D18 |
| `tests/unit/native-p4-git-reservation.test.ts` | 新增 | +45 / −0 | 保留；D17、D18 |
| `tests/unit/native-p4-git-source.test.ts` | 新增 | +442 / −0 | 保留；D17、D18 |
| `tests/unit/native-p4-git.test.ts` | 新增 | +213 / −0 | 保留；D17、D18 |
| `tests/unit/native-p4-history-content-source.test.ts` | 新增 | +53 / −0 | 保留；D29 |
| `tests/unit/native-p4-mode-control.test.ts` | 新增 | +128 / −0 | 保留；D29 |
| `tests/unit/native-p4-model-control.test.ts` | 新增 | +197 / −0 | 保留；D29 |
| `tests/unit/native-p4-models.test.ts` | 新增 | +377 / −0 | 保留；D29 |
| `tests/unit/native-p4-session-effects.test.ts` | 新增 | +91 / −0 | 保留；D29 |
| `tests/unit/native-p4-session-rename-guard.test.ts` | 新增 | +43 / −0 | 保留；D29 |
| `tests/unit/native-p4-session-source.test.ts` | 新增 | +268 / −0 | 保留；D29 |
| `tests/unit/native-p4-sessions.test.ts` | 新增 | +193 / −0 | 保留；D29 |
| `tests/unit/native-p4-tasks.test.ts` | 新增 | +134 / −0 | 保留；D29 |
| `tests/unit/native-p4-usage.test.ts` | 新增 | +275 / −0 | 保留；D29 |
| `tests/unit/native-p4-workflows.test.ts` | 新增 | +264 / −0 | 保留；D17、D18 |
| `tests/unit/native-p4-worktree-helper.test.ts` | 新增 | +155 / −0 | 保留；D29 |
| `tests/unit/native-p4-worktree-lifecycle.test.ts` | 新增 | +43 / −0 | 保留；D29 |
| `tests/unit/native-p4-worktree-source.test.ts` | 新增 | +61 / −0 | 保留；D29 |
| `tests/unit/native-pending-navigation-source.test.ts` | 新增 | +33 / −0 | 保留；D29 |
| `tests/unit/native-policy-ipc-owner.test.ts` | 新增 | +31 / −0 | 保留；D29 |
| `tests/unit/native-queue.test.ts` | 新增 | +186 / −0 | 保留；D29 |
| `tests/unit/native-reading-store.test.ts` | 新增 | +150 / −0 | 保留；D29 |
| `tests/unit/native-references.test.ts` | 新增 | +119 / −0 | 保留；D29 |
| `tests/unit/native-remote-resources.test.ts` | 新增 | +234 / −0 | 保留；D29 |
| `tests/unit/native-session-migration-publication.test.ts` | 新增 | +192 / −0 | 保留；D29 |
| `tests/unit/native-system-url.test.ts` | 新增 | +75 / −0 | 保留；D29 |
| `tests/unit/native-task-receipts.test.ts` | 新增 | +224 / −0 | 保留；D29 |
| `tests/unit/native-text-references.test.ts` | 新增 | +175 / −0 | 保留；D29 |
| `tests/unit/native-workspace.test.ts` | 新增 | +104 / −0 | 保留；D29 |
| `tests/unit/permission-runtime.test.ts` | 新增 | +320 / −0 | 保留；D29 |
| `tests/unit/plugin-manager-lifecycle.test.ts` | 新增 | +158 / −0 | 保留；D19 |
| `tests/unit/policy-client-entry.test.ts` | 新增 | +32 / −0 | 保留；D07、D08 |
| `tests/unit/profile-small-stores-shutdown.test.ts` | 新增 | +257 / −0 | 保留；D29 |
| `tests/unit/provider-auth-paths.test.ts` | 新增 | +58 / −0 | 保留；D30 |
| `tests/unit/provider-auth-shutdown.test.ts` | 新增 | +167 / −0 | 保留；D30 |
| `tests/unit/provider-visibility-guard.test.ts` | 新增 | +96 / −0 | 保留；D05 |
| `tests/unit/run-store-shutdown.test.ts` | 新增 | +185 / −0 | 保留；D29 |
| `tests/unit/sdk-rpc-node-patch.test.ts` | 新增 | +88 / −0 | 保留；D29 |
| `tests/unit/sdk-rpc-node-process.test.ts` | 新增 | +60 / −0 | 保留；D29 |
| `tests/unit/session-migration.test.ts` | 修改 | +87 / −0 | 保留；D29 |
| `tests/unit/session-publication.test.ts` | 新增 | +165 / −0 | 保留；D29 |
| `tests/unit/support/profile-pipe-peer.ts` | 新增 | +54 / −0 | 保留；D29 |
| `tests/unit/support/sdk-rpc-patch-fixture.ts` | 新增 | +34 / −0 | 保留；D29 |
| `tests/unit/terminal-service-shutdown.test.ts` | 新增 | +145 / −0 | 保留；D20 |
| `tests/unit/tool-permission-shutdown.test.ts` | 新增 | +177 / −0 | 保留；D07、D08 |
| `tests/unit/tool-permission-transactions.test.ts` | 新增 | +208 / −0 | 保留；D07、D08 |
| `tests/unit/verification-shutdown.test.ts` | 新增 | +81 / −0 | 保留；D17、D18 |
| `tsconfig.node.json` | 修改 | +1 / −0 | 保留；D29 |
| `tsconfig.test.json` | 修改 | +1 / −0 | 保留；D29 |

## 5. 复核方式

本表数据来自固定 Git 对象。若分支尖端变化，可重新计算：

```sh
git diff --name-status --no-renames 3af6c7e572d60ebb41d4130471b9f54e6c2718b1 55857cb0df67295151560bed70db53f6b3b91b20
git diff --numstat --no-renames 3af6c7e572d60ebb41d4130471b9f54e6c2718b1 55857cb0df67295151560bed70db53f6b3b91b20
git diff --name-status --no-renames 3af6c7e572d60ebb41d4130471b9f54e6c2718b1 9d038715eb5564c5ab57a2a762baf9af3de4de64
git diff --numstat --no-renames 3af6c7e572d60ebb41d4130471b9f54e6c2718b1 9d038715eb5564c5ab57a2a762baf9af3de4de64
```

本轮仅完成静态盘点及临时文本探测；实际合并、类型检查、测试、构建、GUI 与真实业务验证留待对应授权。
