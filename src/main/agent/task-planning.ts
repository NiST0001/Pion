import { mkdir, readFile, unlink, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { Type as SchemaType } from 'typebox'
import { randomUUID as createTaskUUID } from 'node:crypto'
import type { ExtensionAPI, ExtensionFactory } from '@earendil-works/pi-coding-agent'
import { TASK_STATUSES } from '../../shared/types'
import { TASK_TOOL_NAMES } from '../../shared/task-history'

/** Compiled, application-owned factory; publish is never exposed on ExtensionAPI. */
type TaskEdit = import('../../shared/desktop-protocol/native-p4-tasks').TaskEdit
export type TaskEditor = (change: TaskEdit, manager: unknown) => Promise<string>
export function createNativeTaskFactory(publish: (tasks: unknown, manager: unknown, entry?: unknown) => Promise<void>,
  bind?: (edit: TaskEditor) => void): ExtensionFactory {
  return pi => ownedNativeTaskFactory(pi, { Type: SchemaType, randomUUID: createTaskUUID, statuses: TASK_STATUSES, names: TASK_TOOL_NAMES }, publish, bind)
}

/**
 * Materialize Oneiron's native, session-persistent task tool as an explicit CLI
 * extension. It is bundled by Oneiron and does not depend on rpiv-todo or any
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
  return `import { Type } from "typebox";\nimport { randomUUID } from "node:crypto";\nexport default function (pi) { return (${ownedNativeTaskFactory.toString()})(pi, { Type, randomUUID, statuses: ${JSON.stringify(TASK_STATUSES)}, names: ${JSON.stringify(TASK_TOOL_NAMES)} }); }\n`
}

function ownedNativeTaskFactory(pi: ExtensionAPI, dependencies: { Type: typeof SchemaType; randomUUID: typeof createTaskUUID; statuses: typeof TASK_STATUSES; names: typeof TASK_TOOL_NAMES }, publish?: (tasks: unknown, manager: unknown, entry?: unknown) => Promise<void>, bind?: (edit: TaskEditor) => void) {
const { Type, randomUUID, statuses: STATUSES } = dependencies
const [TOOL_NAME] = dependencies.names;
const historyTools = [...dependencies.names, "todo"];
const ACTIONS = ["clear", "create", "update", "delete", "list", "get", "create_many", "update_many", "advance"] as const;
const POLICY = [
  "## Oneiron tasks",
  "- Use only " + TOOL_NAME + " for tracked work. Track complex investigations and multi-part changes. Answer questions, proposals and simple edits directly; a request for a plan alone is not approval to execute.",
  "- Write in the user's language. Split by independently verifiable outcomes of comparable scope, not tool calls or generic phases. Merge small steps and revise as needed.",
  "- Keep titles stable: verb + deliverable. The panel shows IDs, status and dependencies. Use status and blockedBy; omit checkboxes, progress labels and dependency lists from the text.",
  "- Continue the same goal across messages. Check list/get if unsure; preserve IDs, progress and dependencies. Side questions leave work paused. Use clear only for a deliberate replacement or requested reset; explain unfinished work first and ask when intent is ambiguous.",
  "- Keep exactly one task in_progress while working. Check dependencies before starting; update activeForm at meaningful milestones. Complete only verified outcomes.",
  "- Use blocked for technical obstacles, waiting for a user decision or input, and cancelled for dropped scope. Explain why in reason; continue independent work. Never infer permission or force completion to end a reply.",
  "- Register remaining work before closing the last item. After completion or cancellation, create starts a new plan; for same-goal follow-ups first update an existing task back to pending/in_progress, then append."
].join("\n");

const fields = {
  id: Type.Optional(Type.Number({ description: "Task ID for update, delete or get" })),
  subject: Type.Optional(Type.String({ description: "Required on create: verb + deliverable only; no IDs, status or checklist markers" })),
  description: Type.Optional(Type.String({ description: "Acceptance criteria or relevant outcome; avoid repeating the title" })),
  activeForm: Type.Optional(Type.String({ description: "Current action, without a status prefix or repeated title" })),
  status: Type.Optional(Type.Enum([...STATUSES], { type: "string" })),
  reason: Type.Optional(Type.String({ description: "Blocker, required user decision or cancellation reason" })),
  blockedBy: Type.Optional(Type.Array(Type.Number(), { description: "Prerequisite IDs; the panel shows each status automatically" })),
  addBlockedBy: Type.Optional(Type.Array(Type.Number())),
  removeBlockedBy: Type.Optional(Type.Array(Type.Number())),
};
const Patch = Type.Object(fields);
type TaskPatch = import("typebox").Static<typeof Patch>;
type Task = {
  id: number | string;
  subject: string;
  status: typeof STATUSES[number];
  blockedBy: number[];
  reason?: string;
  description?: string;
  activeForm?: string;
};
const Params = Type.Object({
  action: Type.Enum([...ACTIONS], { type: "string" }),
  ...fields,
  tasks: Type.Optional(Type.Array(Patch, { minItems: 1, description: "create_many: subjects in ID order; update_many: patches with IDs" })),
  complete: Type.Optional(Type.Number({ description: "advance: current task ID to complete" })),
  start: Type.Optional(Type.Number({ description: "advance: next task ID to start" })),
  includeDeleted: Type.Optional(Type.Boolean()),
});

let tasks: Task[] = [];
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
        && historyTools.includes(entry.message.toolName))));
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

function settledPlan() {
  const visible = tasks.filter(task => task.status !== "deleted");
  return visible.length > 0 && visible.every(task => task.status === "completed" || task.status === "cancelled");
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
      || (task.reason !== undefined && typeof task.reason !== "string")
      || (task.activeForm !== undefined && typeof task.activeForm !== "string")
      || (task.blockedBy !== undefined && (!Array.isArray(task.blockedBy) || !task.blockedBy.every(Number.isFinite)))) return undefined;
  }
  const restored = details.tasks.map((task: any) => ({
    id: task.id, subject: task.subject, description: task.description,
    activeForm: task.activeForm, reason: task.reason, status: task.status || "pending",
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
      if (message.role !== "toolResult" || !historyTools.includes(message.toolName) || message.isError) continue;
      details = message.details;
      nativePlan = message.toolName !== "todo";
    }
    const restored = restoredSnapshot(details, nativePlan);
    if (!restored) continue;
    tasks = restored.tasks;
    nextId = restored.nextId;
    planId = restored.planId;
    return;
  }
}

function requireId(id: number | undefined, action: string, rows: Task[] | Map<Task["id"], Task> = tasks) {
  if (id === undefined || !Number.isFinite(id)) throw new Error(TOOL_NAME + " requires a numeric id for " + action);
  const task = Array.isArray(rows) ? rows.find(candidate => candidate.id === id) : rows.get(id);
  if (!task) throw new Error(TOOL_NAME + " #" + id + " was not found");
  return task;
}

function applyFields(task: Task, patch: TaskPatch) {
  if (patch.subject?.trim()) task.subject = patch.subject.trim();
  if (patch.description !== undefined) task.description = patch.description;
  if (patch.status && patch.status !== task.status) {
    task.status = patch.status;
    delete task.reason;
    if (patch.status !== "in_progress") delete task.activeForm;
  }
  if (patch.reason !== undefined) task.reason = patch.reason;
  if (patch.activeForm !== undefined) task.activeForm = patch.activeForm;
  const deps = new Set<number>(patch.blockedBy ?? task.blockedBy);
  for (const id of patch.addBlockedBy ?? []) deps.add(id);
  for (const id of patch.removeBlockedBy ?? []) deps.delete(id);
  if (typeof task.id === "number" && deps.has(task.id)) throw new Error("A Oneiron task cannot block itself");
  task.blockedBy = [...deps];
}

function response(action: string, text: string): any {
  return {
    content: [{ type: "text", text }],
    details: { action, tasks: snapshot(), nextId, native: "pion", completed: settledPlan() && tasks.some(task => task.status === "completed"), ...(planId ? { planId } : {}) },
  };
}

function formatTasks(list: Task[]) {
  const heading = "Oneiron · " + (settledPlan() ? "archived" : "next ID #" + nextId);
  if (!list.length) return heading + " · no matching tasks";
  const states = new Map(tasks.map(task => [task.id, task.status]));
  const lines = list.map(task => {
    const deps = task.blockedBy.map(id => "#" + id + " [" + (states.get(id) ?? "unknown") + "]");
    const ready = task.status === "pending" && task.blockedBy.every(id => states.get(id) === "completed");
    return [
      "#" + task.id + " [" + task.status + "] " + task.subject,
      ready && "Ready",
      task.status === "in_progress" && task.activeForm && "Doing: " + task.activeForm,
      task.reason && "Reason: " + task.reason,
      deps.length && "Depends on: " + deps.join(", "),
      task.description && "Details: " + task.description,
    ].filter(Boolean).join("\n  ");
  });
  return [heading, ...lines].join("\n");
}

{
  pi.registerTool({
    name: TOOL_NAME,
    label: "Oneiron Tasks",
    description: "Manage the current branch's plan. list (optional status filter) and get show details and prerequisites. delete hides an item; clear resets the plan.",
    promptSnippet: "Track deliverables and dependencies across messages",
    promptGuidelines: [
      "Prefer create_many or update_many with tasks. Use advance(complete, start, activeForm) to finish the active task and start a ready pending task in one snapshot."
    ],
    parameters: Params,
    execute: (_toolCallId, params, _signal, _onUpdate, ctx) => execute(params, ctx),
  });

  // Keep UI edits on the same branch, ID allocator and append path as oneiron_task.
  bind?.(async (change, sessionManager) => {
    if (!pi.getActiveTools().includes(TOOL_NAME)) throw new Error("Task planning inactive");
    const ctx = { sessionManager };
    if (!hasAuthority(sessionManager)) await restore(ctx);
    if (change.action === "clearCompleted") {
      const completed = tasks.filter(t => t.status === "completed").map(t => ({ id: Number(t.id), status: "deleted" as const }));
      if (completed.length) await execute({ action: "update_many", tasks: completed }, ctx, true);
    } else if (change.action === "create") {
      await execute(change, ctx, true);
    } else {
      const task = requireId(change.id, change.action);
      if (task.status === "deleted") throw new Error("Task removed");
      if (change.action === "start") {
        return "请开始执行任务 #" + task.id + "：" + task.subject
          + (task.description ? "\n" + task.description : "") + "\n请用 " + TOOL_NAME + " 同步进度。";
      }
      const patch = change.action === "complete" || change.action === "reopen"
        ? { action: "update" as const, id: task.id as number, status: change.action === "complete" ? "completed" as const : "pending" as const }
        : change.action === "delete" ? { action: "delete" as const, id: change.id } : change;
      await execute(patch as import("typebox").Static<typeof Params>, ctx, true);
    }
    return "";
  });

  async function execute(params: import("typebox").Static<typeof Params>, ctx: any, restored = false) {
      // appendEntry uses this runtime's current session branch. Mutations commit
      // before returning, even when invoked inside a script with no toolResult.
      const appendScope = publish ? JSON.stringify([ctx.sessionManager.getSessionId(), ctx.sessionManager.getSessionFile()]) : undefined;
      const action = params.action;
      const mutation = action !== "list" && action !== "get";
      if (appendScope && unknownAppendScopes.has(appendScope) && mutation) {
        throw new Error("Native task append outcome unknown; reopen the runtime before another mutation");
      }
      if (publish && !restored && !hasAuthority(ctx.sessionManager)) await restore(ctx);
      if (action === "get") return response(action, formatTasks([requireId(params.id, action)]));
      if (action === "list") {
        const visible = tasks.filter(task => (params.includeDeleted || task.status !== "deleted")
          && (!params.status || task.status === params.status));
        return response(action, formatTasks(visible));
      }
      const before = { tasks, nextId, planId };
      const finish = async (action: string, text: string, planStart = false) => {
        if (tasks.length && !planId) planId = randomUUID();
        const result = response(action, text);
        if (planStart) result.details.planStart = true;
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
        return result;
      };
      if (action === "clear") {
        tasks = [];
        nextId = 1;
        planId = undefined;
        return finish(action, "Cleared " + before.tasks.length + " Oneiron task(s)");
      }

      // Edit a private draft. Only the final state matters for a handoff:
      // a batch may start its next task before listing the outgoing one.
      const creating = action === "create" || action === "create_many";
      const planStart = creating && (!tasks.length || settledPlan());
      const draft = planStart ? [] : snapshot();
      let next = planStart ? 1 : nextId;
      let changes: TaskPatch[];
      if (action === "advance") {
        const from = requireId(params.complete, action);
        const to = requireId(params.start, action);
        if (from.status !== "in_progress" || to.status !== "pending") {
          throw new Error("advance requires an in_progress task and a pending successor");
        }
        changes = [{ id: params.complete, status: "completed" },
          { id: params.start, status: "in_progress", activeForm: params.activeForm }];
      } else if (action === "create_many" || action === "update_many") {
        if (!params.tasks?.length) throw new Error(action + " requires tasks");
        changes = params.tasks;
      } else {
        changes = [action === "delete" ? { id: params.id, status: "deleted" as const } : params];
      }
      const changed = new Map<Task["id"], Task>();
      const rows = action === "update_many" ? new Map(draft.map(task => [task.id, task])) : draft;
      for (const patch of changes) {
        const task: Task = creating
          ? { id: next++, subject: "", status: "pending", blockedBy: [] }
          : requireId(patch.id, action, rows);
        applyFields(task, patch);
        if (creating) {
          if (!task.subject) throw new Error(TOOL_NAME + " create requires subject");
          draft.push(task);
        }
        changed.set(task.id, task);
      }
      const active = draft.filter(task => task.status === "in_progress");
      if (active.length > 1) throw new Error(TOOL_NAME + " #" + active[0].id + " is already in_progress; complete or pause it first");
      tasks = draft;
      nextId = next;
      if (planStart) planId = randomUUID();
      const summary = [...changed.values()].map(task => "#" + task.id + " [" + task.status + "] " + task.subject);
      return finish(action, summary.join("\n"), planStart);
  }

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
    // Oneiron's plan extension is loaded before this extension. Do not re-add
    // oneiron_task after plan mode has reduced the active tools to read-only ones.
    if (!planModeEnabled(ctx)) ensureToolActive();
    await restore(ctx);
  });
  pi.on("session_tree", async (_event, ctx) => restore(ctx));
  pi.on("session_compact", async (_event, ctx) => restore(ctx));
  pi.on("before_agent_start", async (event) => {
    const tools = event.systemPromptOptions && event.systemPromptOptions.selectedTools;
    if (!(tools ?? pi.getActiveTools()).includes(TOOL_NAME)) return undefined;
    return { systemPrompt: event.systemPrompt + "\n\n" + POLICY };
  });
}
}
