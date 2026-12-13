import { mkdir, readFile, unlink, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { Type as SchemaType } from 'typebox'
import { randomUUID as createTaskUUID } from 'node:crypto'
import type { ExtensionAPI, ExtensionFactory } from '@earendil-works/pi-coding-agent'

/** Compiled, application-owned factory; publish is never exposed on ExtensionAPI. */
export function createNativeTaskFactory(publish: (tasks: unknown, manager: unknown, entry?: unknown) => Promise<void>): ExtensionFactory {
  return pi => ownedNativeTaskFactory(pi, { Type: SchemaType, randomUUID: createTaskUUID }, publish)
}

/**
 * Materialize Pion's native, session-persistent task tool as an explicit CLI
 * extension. It is bundled by Pion and does not depend on rpiv-todo or any
 * package in the user's Pi settings.
 */
export async function ensureNativeTaskExtension(userData: string): Promise<string> {
  const runtimeDir = join(userData, 'runtime')
  const path = join(runtimeDir, 'pion-native-task-extension.ts')
  const legacyPolicyPath = join(runtimeDir, 'pion-task-planning-extension.ts')

  const source = nativeTaskExtensionSource()
  await mkdir(dirname(path), { recursive: true })
  try {
    if (await readFile(path, 'utf8') === source) {
      await unlink(legacyPolicyPath).catch(() => undefined)
      return path
    }
  } catch {
    // Missing/stale runtime extension is written below.
  }
  await writeFile(path, source, 'utf8')
  await unlink(legacyPolicyPath).catch(() => undefined)
  return path
}

/** Exported for source-level regression tests without loading Electron. */
export function nativeTaskExtensionSource(): string {
  return `import { Type } from "typebox";\nimport { randomUUID } from "node:crypto";\nexport default function (pi) { return (${ownedNativeTaskFactory.toString()})(pi, { Type, randomUUID }); }\n`
}

function ownedNativeTaskFactory(pi: ExtensionAPI, dependencies: { Type: typeof SchemaType; randomUUID: typeof createTaskUUID }, publish?: (tasks: unknown, manager: unknown, entry?: unknown) => Promise<void>) {
const { Type, randomUUID } = dependencies
const TOOL_NAME = "pion_task";
const ACTIONS = ["clear", "create", "update", "delete", "list", "get"] as const;
const STATUSES = ["pending", "in_progress", "completed", "deleted"] as const;
const POLICY = [
  "## Pion native task continuity policy",
  "- Use pion_task as the only task-management tool. Never call todo or rely on an external todo plugin.",
  "- Decide whether to continue, revise, or replace the existing plan from the user's goal and the current session branch's tasks. A new user message is not a plan reset.",
  "- For follow-ups, corrections, or requests to continue the same goal, reuse task ids, completed progress, and dependencies; update or append tasks as needed. Use list/get when the existing task state is unclear.",
  "- Use clear only when you decide a genuinely different goal needs a replacement plan or the user asks to discard/reset it. Before replacing unfinished work, explain what is being set aside; ask if the user's intent is consequentially ambiguous. Do not silently lose unfinished work.",
  "- Trivial questions and conversational turns do not require a new plan and must not clear an existing one. Do not resume unrelated work merely because it remains on the list.",
  "- Choose task count and granularity from the actual work: independently executable, verifiable steps with dependencies where useful.",
  "- Mark a task in_progress before working on it and completed only after its completion criteria are met. Keep exactly one task in_progress while working; pause it to pending before switching tasks.",
  "- A plan may span multiple user messages. Preserve unfinished tasks and report progress, blockers, and next steps honestly; do not mark work completed or clear it merely to end a response. Task state is not authorization to bypass tool permissions or user approval.",
  "- When every non-deleted task is completed (and at least one exists), Pion archives/hides the completed plan but keeps it readable through list/get. Do not clear it merely to finish a reply.",
  "- After a completed plan, create starts a new goal with fresh task IDs. For corrections or more work on the SAME goal, first update an existing task back to pending/in_progress, then append tasks; preserve its plan identity and dependencies. Do not mark the last task completed until all known goal work is accounted for.",
  "- Pending work, including waiting for authorization, survives replies and new messages. Ordinary questions neither resume unrelated work nor reset a plan."
].join("\n");

// Keep a provider-compatible string enum with TypeBox inference on both SDKs.
const Params = Type.Object({
  action: Type.Enum([...ACTIONS], { type: "string" }),
  id: Type.Optional(Type.Number({ description: "Task id for update, delete, or get" })),
  subject: Type.Optional(Type.String({ description: "Short imperative task title" })),
  description: Type.Optional(Type.String({ description: "Optional task details" })),
  activeForm: Type.Optional(Type.String({ description: "Present-continuous label while in progress" })),
  status: Type.Optional(Type.Enum([...STATUSES], { type: "string" })),
  blockedBy: Type.Optional(Type.Array(Type.Number())),
  addBlockedBy: Type.Optional(Type.Array(Type.Number())),
  removeBlockedBy: Type.Optional(Type.Array(Type.Number())),
  includeDeleted: Type.Optional(Type.Boolean()),
});

let tasks: any[] = [];
let nextId = 1;
let planId: string | undefined;
// These are actual objects observed at this factory's successful append boundary.
// History labels/UUIDs remain display/continuity data and confer no authority.
const ownedEntries = new WeakSet<object>();
const unknownAppendScopes = new Set<string>();
let authority: { manager: any; entry: any } | undefined;

function authorityCurrent(manager: any) {
  if (!authority || authority.manager !== manager || !ownedEntries.has(authority.entry)) return false;
  const owned = authority.entry;
  if (manager.getEntry(owned.id) !== owned) return false;
  if (manager.getLeafId() === owned.id) return true;
  const branch = manager.getBranch();
  const index = branch.lastIndexOf(owned);
  return index >= 0 && !branch.some((entry: any, i: number) => i > index && (
      (entry.type === "custom" && entry.customType === "pion-task-state")
      || (entry.type === "message" && entry.message?.role === "toolResult"
        && [TOOL_NAME, "todo"].includes(entry.message.toolName))));
}

// Projection is observational. Always await its actual settlement, while an
// unavailable witness/pipe only removes private authority from this factory.
async function observe(tasks: unknown, manager: any, entry?: unknown) {
  try {
    await publish?.(tasks, manager, entry);
    return true;
  } catch {
    return false;
  }
}

async function invalidate(manager: any) {
  authority = undefined;
  await observe(null, manager);
}

function hasAuthority(manager: any) {
  try { return authorityCurrent(manager); } catch { return false; }
}

function completedPlan() {
  const active = tasks.filter((task) => task.status !== "deleted");
  return active.length > 0 && active.every((task) => task.status === "completed");
}

function snapshot() {
  return tasks.map((task) => ({ ...task, blockedBy: [...(task.blockedBy || [])] }));
}

function restoredSnapshot(details: any, nativePlan: boolean) {
  if (!details || !Array.isArray(details.tasks)) return undefined;
  for (const task of details.tasks) {
    if (!task || (typeof task.id !== "number" && typeof task.id !== "string")
      || (typeof task.id === "number" && !Number.isFinite(task.id))
      || typeof task.subject !== "string"
      || (task.status !== undefined && !STATUSES.includes(task.status))
      || (task.description !== undefined && typeof task.description !== "string")
      || (task.activeForm !== undefined && typeof task.activeForm !== "string")
      || (task.blockedBy !== undefined && (!Array.isArray(task.blockedBy) || !task.blockedBy.every(Number.isFinite)))) return undefined;
  }
  const restored = details.tasks.map((task: any) => ({
    id: task.id, subject: task.subject, description: task.description,
    activeForm: task.activeForm, status: task.status || "pending",
    blockedBy: [...(task.blockedBy || [])],
  }));
  const minimumId = restored.reduce((max: number, task: any) => Math.max(max, Number(task.id) || 0), 0) + 1;
  if (details.nextId !== undefined && (!Number.isSafeInteger(details.nextId) || details.nextId < minimumId)) return undefined;
  // Optional identity must agree with history projection. Invalid metadata
  // cannot discard otherwise valid tasks or give a legacy todo a native ID.
  const restoredPlanId = nativePlan && typeof details.planId === "string"
    && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(details.planId)
    && (details.planStart === undefined || typeof details.planStart === "boolean")
    && (details.completed === undefined || typeof details.completed === "boolean")
    ? details.planId : undefined;
  return { tasks: restored, nextId: details.nextId === undefined ? minimumId : details.nextId, planId: restoredPlanId };
}

async function restore(ctx: any) {
  // Session/tree/compaction are history restoration, never owned writes. A
  // compaction replacement needs a fresh verified write to regain authority.
  await invalidate(ctx.sessionManager);
  tasks = [];
  nextId = 1;
  planId = undefined;
  const branch = ctx.sessionManager.getBranch();
  for (let index = branch.length - 1; index >= 0; index--) {
    const entry = branch[index];
    let details;
    let nativePlan = false;
    if (entry.type === "custom" && entry.customType === "pion-task-state" && entry.data?.native === "pion") {
      details = entry.data;
      nativePlan = true;
    } else if (entry.type === "message") {
      const message = entry.message;
      if (message.role !== "toolResult" || ![TOOL_NAME, "todo"].includes(message.toolName) || message.isError) continue;
      details = message.details;
      nativePlan = message.toolName === TOOL_NAME;
    }
    const restored = restoredSnapshot(details, nativePlan);
    if (!restored) continue;
    tasks = restored.tasks;
    nextId = restored.nextId;
    planId = restored.planId;
    return;
  }
}

function requireId(params: any) {
  if (!Number.isFinite(params.id)) throw new Error("pion_task requires a numeric id for " + params.action);
  const task = tasks.find((candidate) => candidate.id === params.id);
  if (!task) throw new Error("pion_task #" + params.id + " was not found");
  return task;
}

function assertSingleActive(id: number | string) {
  const active = tasks.find((task) => task.status === "in_progress" && task.id !== id);
  if (active) throw new Error("pion_task #" + active.id + " is already in_progress; complete or pause it first");
}

function response(action: string, text: string): any {
  return {
    content: [{ type: "text", text }],
    details: { action, tasks: snapshot(), nextId, native: "pion", completed: completedPlan(), ...(planId ? { planId } : {}) },
  };
}

function formatTasks(list: any[]) {
  if (list.length === 0) return "No Pion tasks";
  return list.map((task) => {
    const mark = task.status === "completed" ? "✓" : task.status === "in_progress" ? "◐" : task.status === "deleted" ? "×" : "○";
    return mark + " #" + task.id + " [" + task.status + "] " + task.subject;
  }).join("\n");
}

{
  pi.registerTool({
    name: TOOL_NAME,
    label: "Pion Tasks",
    description: "Native Pion task planning. Actions: clear, create, update, delete, list, get. Status: pending, in_progress, completed, deleted.",
    promptSnippet: "Manage multi-step plans across messages; decide whether to continue, revise, or replace existing tasks",
    promptGuidelines: [
      "Use pion_task when the work benefits from a tracked plan; choose independently verifiable tasks based on the actual work.",
      "Inspect existing tasks when needed. Continue or revise the same goal across user messages; clear only for a deliberate plan replacement or requested reset, not on every message.",
      "Keep exactly one task in_progress while working. Complete only finished work; preserve unfinished tasks and explain blockers or pauses without bypassing user approval.",
      "All completed tasks are archived/hidden but remain readable. create after full completion starts a new goal; for same-goal follow-ups first reopen an existing task with update, then append tasks."
    ],
    parameters: Params,
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      // appendEntry uses this runtime's current session branch. Mutations commit
      // before returning, even when invoked inside a script with no toolResult.
      const appendScope = publish ? JSON.stringify([ctx.sessionManager.getSessionId(), ctx.sessionManager.getSessionFile()]) : undefined;
      if (appendScope && unknownAppendScopes.has(appendScope) && ["clear", "create", "update", "delete"].includes(params.action)) {
        throw new Error("Native task append outcome unknown; reopen the runtime before another mutation");
      }
      if (publish && !hasAuthority(ctx.sessionManager)) await restore(ctx);
      const before = { tasks: snapshot(), nextId, planId };
      const finish = async (action: string, text: string, planStart = false) => {
        if (tasks.length && !planId) planId = randomUUID();
        const result = response(action, text);
        if (planStart) result.details.planStart = true;
        if (["clear", "create", "update", "delete"].includes(action)) {
          const manager = ctx?.sessionManager;
          let priorLeaf: string | null | undefined;
          if (publish) {
            try { priorLeaf = manager.getLeafId(); } catch { /* No source witness. */ }
          }
          // Preserve the SDK's synchronous append success/throw contract. Only
          // an actual append failure rolls local state back and errors the tool.
          try {
            pi.appendEntry("pion-task-state", result.details);
          } catch (error) {
            // An SDK throw supplies no durable no-write receipt. Preserve the
            // prior local view while isolating further writes to this session.
            if (appendScope) unknownAppendScopes.add(appendScope);
            tasks = before.tasks;
            nextId = before.nextId;
            planId = before.planId;
            await invalidate(manager);
            throw error;
          }
          if (publish) {
            try {
              const leaf = manager.getLeafId();
              const appended = leaf && manager.getEntry(leaf);
              if (priorLeaf === undefined || priorLeaf === leaf || !appended || appended.id !== leaf
                || appended.parentId !== priorLeaf || appended.type !== "custom"
                || appended.customType !== "pion-task-state" || appended.data !== result.details) {
                throw new Error("Native task append source unavailable");
              }
              ownedEntries.add(appended);
              authority = { manager, entry: appended };
              const published = await observe(result.details.tasks, manager, appended);
              if (authority?.entry === appended) {
                if (!published) authority = undefined; // The receipt owner already revoked its own failed publication.
                else if (!hasAuthority(manager)) await invalidate(manager);
              }
            } catch {
              // The append already committed. Witness/cache failure only
              // revokes authority, preserving the original SDK result/facts.
              await invalidate(manager);
            }
          }
        }
        return result;
      };
      if (params.action === "clear") {
        const count = tasks.length;
        tasks = [];
        nextId = 1;
        planId = undefined;
        return finish("clear", "Cleared " + count + " Pion task(s)");
      }

      if (params.action === "create") {
        const subject = String(params.subject || "").trim();
        if (!subject) throw new Error("pion_task create requires subject");
        const status = params.status || "pending";
        if (status === "in_progress") assertSingleActive(-1);
        const planStart = tasks.length === 0 || completedPlan();
        if (planStart) {
          tasks = [];
          nextId = 1;
          planId = randomUUID();
        }
        const task = {
          id: nextId++,
          subject,
          description: typeof params.description === "string" ? params.description : undefined,
          activeForm: typeof params.activeForm === "string" ? params.activeForm : undefined,
          status,
          blockedBy: Array.isArray(params.blockedBy) ? [...new Set(params.blockedBy)] : [],
        };
        tasks.push(task);
        return finish("create", "Created Pion task #" + task.id + ": " + task.subject, planStart);
      }

      if (params.action === "update") {
        const task = requireId(params);
        if (params.status === "in_progress") assertSingleActive(task.id);
        const updated = { ...task, blockedBy: [...(task.blockedBy || [])] };
        if (typeof params.subject === "string" && params.subject.trim()) updated.subject = params.subject.trim();
        if (typeof params.description === "string") updated.description = params.description;
        if (typeof params.activeForm === "string") updated.activeForm = params.activeForm;
        if (params.status) updated.status = params.status;
        let blockedBy = Array.isArray(params.blockedBy) ? [...new Set(params.blockedBy)] : updated.blockedBy;
        if (Array.isArray(params.addBlockedBy)) blockedBy = [...new Set([...blockedBy, ...params.addBlockedBy])];
        if (Array.isArray(params.removeBlockedBy)) {
          const removed = new Set(params.removeBlockedBy);
          blockedBy = blockedBy.filter((id: number) => !removed.has(id));
        }
        if (blockedBy.includes(task.id)) throw new Error("A Pion task cannot block itself");
        updated.blockedBy = blockedBy;
        Object.assign(task, updated);
        return finish("update", "Updated Pion task #" + task.id + " to " + task.status);
      }

      if (params.action === "delete") {
        const task = requireId(params);
        task.status = "deleted";
        return finish("delete", "Deleted Pion task #" + task.id);
      }

      if (params.action === "get") {
        const task = requireId(params);
        return response("get", formatTasks([task]));
      }

      const visible = tasks.filter((task) => {
        if (!params.includeDeleted && task.status === "deleted") return false;
        return !params.status || task.status === params.status;
      });
      return response("list", formatTasks(visible));
    },
  });

  const ensureToolActive = () => {
    const active = pi.getActiveTools();
    const desired = [...new Set([...active.filter((name) => name !== "todo"), TOOL_NAME])];
    if (desired.length !== active.length || desired.some((name, index) => name !== active[index])) {
      pi.setActiveTools(desired);
    }
  };

  function planModeEnabled(ctx: any) {
    let enabled = false;
    for (const entry of ctx.sessionManager.getBranch()) {
      if (entry.type !== "custom" || entry.customType !== "plan-mode-state") continue;
      enabled = entry.data?.enabled === true;
    }
    return enabled;
  }

  pi.on("session_start", async (_event, ctx) => {
    // Pion's plan extension is loaded before this extension. Do not re-add
    // pion_task after plan mode has reduced the active tools to read-only ones.
    if (!planModeEnabled(ctx)) ensureToolActive();
    await restore(ctx);
  });
  pi.on("session_tree", async (_event, ctx) => restore(ctx));
  pi.on("session_compact", async (_event, ctx) => restore(ctx));
  pi.on("before_agent_start", async (event) => {
    const tools = event.systemPromptOptions && event.systemPromptOptions.selectedTools;
    if (Array.isArray(tools) && !tools.includes(TOOL_NAME)) return undefined;
    return { systemPrompt: event.systemPrompt + "\n\n" + POLICY };
  });
}
}
