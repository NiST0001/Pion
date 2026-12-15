import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { ONEIRON_TOOLS, PLAN_READ_ONLY_BUILTIN_TOOL_NAMES, RENAMED_TOOLS } from '../../shared/capabilities'
import type { ExtensionAPI, ExtensionContext, ExtensionFactory } from '@earendil-works/pi-coding-agent'

type PlanState = { version?: number; enabled?: boolean; toolsBeforePlanMode?: string[] }

/** Compiled first-party factory; the callback stays in the composition closure. */
export function createNativePlanModeFactory(publish: (mode: 'build' | 'plan' | null, manager: unknown) => Promise<void>): ExtensionFactory {
  return pi => ownedPlanModeFactory(pi, PLAN_READ_ONLY_BUILTIN_TOOL_NAMES, ONEIRON_TOOLS, RENAMED_TOOLS, publish)
}

/** Materialize Oneiron's first-party read-only plan-mode extension. */
export async function ensureNativePlanModeExtension(userData: string): Promise<string> {
  const path = join(userData, 'runtime', 'pion-plan-mode-extension.ts')

  const source = nativePlanModeExtensionSource()
  await mkdir(dirname(path), { recursive: true })
  try {
    if (await readFile(path, 'utf8') === source) return path
  } catch {
    // Missing or stale runtime extension is written below.
  }
  await writeFile(path, source, 'utf8')
  return path
}

/** Exported for source-level regression tests without loading Electron. */
export function nativePlanModeExtensionSource(): string {
  return `export default function (pi) { return (${ownedPlanModeFactory.toString()})(pi, ${JSON.stringify(PLAN_READ_ONLY_BUILTIN_TOOL_NAMES)}, ${JSON.stringify(ONEIRON_TOOLS)}, new Map(${JSON.stringify([...RENAMED_TOOLS])})); }\n`
}

function ownedPlanModeFactory(pi: ExtensionAPI, READ_ONLY_TOOL_NAMES: readonly string[], tools: typeof ONEIRON_TOOLS,
  renamedTools: ReadonlyMap<string, string>,
  publish?: (mode: 'build' | 'plan' | null, manager: unknown) => Promise<void>) {
const STATE_ENTRY_TYPE = "plan-mode-state";
const DEFAULT_NORMAL_TOOL_NAMES = ["read", "bash", "edit", "write", "grep", "find", "ls", "powershell", tools.task, tools.askUser, tools.generateImage];
const PLAN_COMMANDS = [
  { value: "start", label: "start", description: "进入只读计划模式" },
  { value: "exit", label: "exit", description: "退出计划模式并恢复构建工具" },
  { value: "off", label: "off", description: "退出计划模式并恢复构建工具" },
];
const PLAN_PROMPT = [
  "[ONEIRON PLAN MODE]",
  "你现在处于 Oneiron 计划模式，这是只读的资料收集与任务规划阶段。",
  "规则：",
  "- 严禁修改、创建、删除、移动或覆盖任何文件。",
  "- 严禁执行 bash、PowerShell、终端、安装、提交、迁移或其他可能产生副作用的操作。",
  `- 不要调用 ${tools.task}，也不要把计划转换为 Oneiron 任务；计划只写在你的回复中。`,
  `- 只能使用当前可见的只读资料工具收集信息；关键歧义可用 ${tools.askUser} 向用户提问。`,
  "- 输出现状、发现、风险和分步骤执行方案，然后停止等待用户确认。",
  "- 只有用户明确切换回构建模式并发送执行请求后，才可以开始实际修改。",
].join("\n");

  let enabled = false;
  let toolsBeforePlanMode: string[] | undefined;
  let persistedState = JSON.stringify(stateSnapshot());

  function stateSnapshot() {
    return { version: 1, enabled, toolsBeforePlanMode };
  }

  function availableToolNames() {
    return new Set(pi.getAllTools().map((tool) => tool.name));
  }

  function isReadOnlyBuiltInTool(name: string) {
    const tool = pi.getAllTools().find((candidate) => candidate.name === name);
    if (name === tools.askUser) return tool?.sourceInfo?.source === "sdk";
    return READ_ONLY_TOOL_NAMES.includes(name) && tool?.sourceInfo?.source === "builtin";
  }

  function readOnlyTools() {
    return [...READ_ONLY_TOOL_NAMES, tools.askUser].filter((name) => isReadOnlyBuiltInTool(name));
  }

  function normalTools() {
    const available = availableToolNames();
    return DEFAULT_NORMAL_TOOL_NAMES.filter((name) => available.has(name));
  }

  function enableTools() {
    if (toolsBeforePlanMode === undefined) toolsBeforePlanMode = pi.getActiveTools();
    pi.setActiveTools(readOnlyTools());
  }

  function restoreTools() {
    const previous = toolsBeforePlanMode;
    // An explicit subset (including an empty one) must not reactivate hidden tools.
    const restored = previous ?? normalTools();
    const nativeAsk = isReadOnlyBuiltInTool(tools.askUser) ? [tools.askUser] : [];
    pi.setActiveTools([...new Set([...restored, ...nativeAsk])]);
    toolsBeforePlanMode = undefined;
  }

  function persist() {
    const state = stateSnapshot();
    const serialized = JSON.stringify(state);
    if (serialized === persistedState) return;
    pi.appendEntry(STATE_ENTRY_TYPE, state);
    // Only a successful append becomes the baseline; shutdown can retry a
    // changed state whose earlier append failed.
    persistedState = serialized;
  }

  function restore(ctx: ExtensionContext) {
    const wasEnabled = enabled;
    const capturedTools = toolsBeforePlanMode;
    let restored: PlanState | undefined;
    for (const entry of ctx.sessionManager.getBranch()) {
      if (entry.type !== "custom" || entry.customType !== STATE_ENTRY_TYPE) continue;
      restored = entry.data as PlanState;
    }
    enabled = restored?.enabled === true;
    toolsBeforePlanMode = Array.isArray(restored?.toolsBeforePlanMode)
      ? restored.toolsBeforePlanMode.filter((name) => typeof name === "string").map(name => renamedTools.get(name) ?? name)
      : undefined;
    // The selected branch is the saved baseline, not the previous session.
    // Capture it before enable/restoreTools can capture or clear saved tools.
    persistedState = JSON.stringify(stateSnapshot());
    if (enabled) enableTools();
    else if (wasEnabled || toolsBeforePlanMode !== undefined) {
      // Tree navigation without a saved marker must not replace a captured
      // explicit subset with the default set (which includes mutating tools).
      if (toolsBeforePlanMode === undefined) toolsBeforePlanMode = capturedTools;
      restoreTools();
    }
  }

  async function setMode(nextEnabled: boolean, ctx: ExtensionContext) {
    const unchanged = enabled === nextEnabled;
    try {
      if (nextEnabled) enableTools();
      else if (!unchanged || toolsBeforePlanMode !== undefined) restoreTools();
      enabled = nextEnabled;
      persist();
    } catch (error) {
      // Retire the old display fact without replacing the actual apply/save error.
      try { await publish?.(null, ctx.sessionManager); } catch {}
      throw error;
    }
    ctx.ui.notify(unchanged
      ? (enabled ? "计划模式已经开启。" : "当前已经是构建模式。")
      : (enabled ? "计划模式已开启：仅允许只读资料收集，不会调用任务工具或修改文件。"
        : "计划模式已关闭：构建工具已恢复。请确认方案后发送执行请求。"), "info");
    await publish?.(enabled ? 'plan' : 'build', ctx.sessionManager);
  }

  pi.registerCommand("plan", {
    description: "切换 Oneiron 只读计划模式，不直接执行实现",
    getArgumentCompletions(prefix) {
      const normalized = prefix.trimStart().toLowerCase();
      const matches = normalized === ""
        ? PLAN_COMMANDS
        : PLAN_COMMANDS.filter((item) => item.value.startsWith(normalized));
      return matches.length > 0 ? matches : null;
    },
    handler: async (args, ctx) => {
      const command = (args ?? "").trim().toLowerCase();
      if (command === "start") {
        await setMode(true, ctx);
        return;
      }
      if (command === "exit" || command === "off") {
        await setMode(false, ctx);
        return;
      }
      if (command !== "") {
        ctx.ui.notify("用法：/plan start 或 /plan exit。计划完成后请退出计划模式，再发送执行请求。", "warning");
        return;
      }
      await setMode(!enabled, ctx);
    },
  });

  // Keep the allowlist as an execution-time guard. Active-tool filtering keeps
  // the model from seeing mutating tools, while this gate also blocks tools
  // reactivated by another extension after Plan mode starts.
  pi.on("tool_call", async (event) => {
    if (!enabled) return;
    // MCP connections, deferred discovery and other extensions can activate
    // tools after mode entry. Reapply declarations as well as blocking calls;
    // indirect codemode exposure is not constrained by the active set alone.
    pi.setActiveTools(readOnlyTools());
    if (isReadOnlyBuiltInTool(event.toolName)) return;
    return {
      block: true,
      reason: "Oneiron 计划模式只允许只读资料工具（read/grep/find/ls）和内置提问，已阻止 " + event.toolName + "。请切换到构建模式后再执行。",
    };
  });

  pi.on("before_agent_start", (event) => {
    if (!enabled) return;
    pi.setActiveTools(readOnlyTools());
    return { systemPrompt: event.systemPrompt + "\n\n" + PLAN_PROMPT };
  });

  async function restoreMode(ctx: ExtensionContext) {
    try { restore(ctx); } catch (error) {
      try { await publish?.(null, ctx.sessionManager); } catch {}
      throw error;
    }
    await publish?.(enabled ? 'plan' : 'build', ctx.sessionManager);
  }

  pi.on("session_start", async (_event, ctx) => { await restoreMode(ctx); });
  pi.on("session_tree", async (_event, ctx) => { await restoreMode(ctx); });

  pi.on("session_shutdown", async (_event, ctx) => {
    // An unchanged state must not advance the leaf merely because this
    // runtime is stopping (in particular before conversation-only undo).
    // A reloaded factory receives its own callback; the retired one releases it.
    try { persist(); } finally {
      try { await publish?.(null, ctx.sessionManager); } finally { publish = undefined; }
    }
  });
}
