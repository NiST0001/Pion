import { randomUUID } from 'node:crypto'
import { constants as fsConstants } from 'node:fs'
import { link, mkdir, open, realpath, stat, unlink, type FileHandle } from 'node:fs/promises'
import { basename, dirname, join } from 'node:path'
import type { NativeP4SessionCoreHooks } from '../../../shared/desktop-protocol/native-p4-sessions'
import type { UsageLedgerCollector } from '../../../shared/usage-overview'
import type { SessionModelPreferenceStore } from '../../app-settings'
import { sessionFileParts } from './session-source'

interface FileMutation {
  source: string
  target?: { cwd: string; path: string }
  parentPaths?: ReadonlyMap<string, string>
  hooks: Pick<NativeP4SessionCoreHooks, 'beforeMutation' | 'assertCurrent' | 'committed' | 'newDraft' | 'warning'> & {
    source: Pick<NativeP4SessionCoreHooks['source'], 'cwd' | 'sessionId' | 'sessionPath'>
    realTarget?: NativeP4SessionCoreHooks['realTarget']
  }
  ledger: UsageLedgerCollector
  preferences?: SessionModelPreferenceStore
  assertDestinationFree(path: string): void
  forgetSource(path: string): void
  retain(resources: object): void
}

interface Resources {
  source?: FileHandle
  stage?: FileHandle
  sourceClose?: Promise<void>
  stageClose?: Promise<void>
}

const stamp = (s: Awaited<ReturnType<typeof stat>>) => `${s.dev}:${s.ino}:${s.size}:${s.mtimeMs}:${s.ctimeMs}`

async function closeStage(resources: Resources) {
  resources.stageClose = resources.stage!.close()
  await resources.stageClose
  resources.stage = undefined
  resources.stageClose = undefined
}

async function syncDirectory(resources: Resources, path: string) {
  resources.stage = await open(path, fsConstants.O_RDONLY | fsConstants.O_DIRECTORY | fsConstants.O_NOFOLLOW)
  await resources.stage.sync()
  await closeStage(resources)
}

/** Called after the original writer has stopped. Keep both FDs until the final source check. */
export async function mutateSessionFile({
  source, target, parentPaths, hooks, ledger, preferences, assertDestinationFree, forgetSource, retain
}: FileMutation): Promise<void> {
  const resources: Resources = {}
  const targetPath = target?.path
  let publishedStamp: string | undefined
  const captureUsage = (path: string, warning: string) => ledger.captureSession(path).catch(error => {
    console.warn('[oneiron] usage capture:', error)
    hooks.warning?.(warning)
  })
  try {
    hooks.assertCurrent()
    if (await realpath(source) !== source) throw new Error('Native source path rebound')
    resources.source = await open(source, fsConstants.O_RDONLY | fsConstants.O_NOFOLLOW)
    const before = await resources.source.stat()
    if (!before.isFile() || stamp(before) !== stamp(await stat(source))) throw new Error('Native source stamp changed')
    const { header, body } = sessionFileParts(await resources.source.readFile())
    if (header.type !== 'session' || header.id !== hooks.source.sessionId || header.cwd !== hooks.source.cwd) throw new Error('Native source header changed')
    const sourceCurrent = async () => {
      hooks.assertCurrent()
      if (stamp(before) !== stamp(await resources.source!.stat()) || stamp(before) !== stamp(await stat(source))
        || await realpath(source) !== source) throw new Error('Native source stamp retired')
      hooks.assertCurrent()
    }
    await captureUsage(source, '用量采集失败，本次操作继续；原账本保留。')
    await sourceCurrent()
    if (target && targetPath) {
      const targetDir = dirname(targetPath)
      assertDestinationFree(targetPath)
      // From here failures can follow a real FS mutation. Keep the original journal.
      hooks.beforeMutation()
      await mkdir(targetDir, { recursive: true })
      hooks.assertCurrent()
      if (await realpath(targetDir) !== targetDir) throw new Error('Native destination directory rebound')
      const staged = join(targetDir, `.${basename(source)}.${randomUUID()}.tmp`)
      resources.stage = await open(staged, fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL | fsConstants.O_NOFOLLOW, 0o600)
      const parent = header.parentSession && parentPaths?.get(header.parentSession)
      const targetHeader = Buffer.from(JSON.stringify({ ...header, cwd: target.cwd, ...(parent && { parentSession: parent }) }))
      await resources.stage.writeFile([targetHeader, body])
      await resources.stage.sync()
      const stagedIdentity = await resources.stage.stat()
      await closeStage(resources)
      await sourceCurrent()
      await link(staged, targetPath)
      hooks.committed(targetPath)
      // Retire our extra hard link before capturing the destination stamp:
      // unlink changes this inode's ctime, even while its bytes stay unchanged.
      await unlink(staged)
      await syncDirectory(resources, targetDir)
      // Destination is the exact privately written bytes, with the original SDK ID.
      resources.stage = await open(targetPath, fsConstants.O_RDONLY | fsConstants.O_NOFOLLOW)
      const actual = await resources.stage.stat()
      publishedStamp = stamp(actual)
      const published = await resources.stage.readFile()
      if (!actual.isFile() || actual.dev !== stagedIdentity.dev || actual.ino !== stagedIdentity.ino || actual.nlink !== 1
        || !published.subarray(0, targetHeader.length).equals(targetHeader) || !published.subarray(targetHeader.length).equals(body)
        || await realpath(targetPath) !== targetPath
        || stamp(await resources.stage.stat()) !== publishedStamp || stamp(await stat(targetPath)) !== publishedStamp) throw new Error('Published native session changed')
      // Keep this exact verified destination FD through ledger and preferences.
      await captureUsage(targetPath, '目标用量采集失败，本次操作继续；原账本保留。')
      await sourceCurrent()
      const preference = preferences?.getSessionModel(source)
      if (preference) await preferences!.setSessionModel(targetPath, preference)
      await sourceCurrent()
      if (stamp(await resources.stage.stat()) !== publishedStamp
        || await realpath(targetPath) !== targetPath || stamp(await stat(targetPath)) !== publishedStamp) throw new Error('Native destination stamp retired')
      await closeStage(resources)
    } else { hooks.beforeMutation() }
    await sourceCurrent()
    if (targetPath && (await realpath(targetPath) !== targetPath || stamp(await stat(targetPath)) !== publishedStamp)) throw new Error('Native destination stamp retired')
    hooks.assertCurrent()
    await unlink(source)
    forgetSource(source)
    if (!targetPath) hooks.committed()
    resources.sourceClose = resources.source.close()
    await resources.sourceClose
    resources.source = undefined
    await syncDirectory(resources, dirname(source))
    if (target) hooks.realTarget?.({ cwd: target.cwd, sessionPath: target.path, sessionId: header.id! }, '', [])
    else hooks.newDraft?.(hooks.source.cwd)
  } catch (error) {
    // A failed close remains attached to its original handle and Promise.
    if (resources.source && !resources.sourceClose) {
      resources.sourceClose = resources.source.close()
      try { await resources.sourceClose; resources.source = undefined } catch { /* retain original close Promise and FD */ }
    }
    if (resources.stage && !resources.stageClose) {
      try { await closeStage(resources) } catch { /* retained below */ }
    }
    if (resources.source || resources.stage) retain(resources)
    throw error
  }
}
