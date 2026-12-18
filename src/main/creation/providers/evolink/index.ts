import { createWriteStream, openAsBlob } from 'node:fs'
import { basename, dirname, extname, join } from 'node:path'
import { pipeline } from 'node:stream/promises'
import type { CreationGuard, GenerationJob, OpenProject } from '../../../../shared/creation'
import { downloadDirectory, reportPercent, type Result } from '../mapping'
import { evoRequest } from './request'

const api = 'https://api.evolink.ai/v1'
const upload = 'https://files-api.evolink.ai/api/v1/files/upload/stream'

interface Task { id: string; status: string; type?: string; progress?: number; results?: string[]; error?: { code?: string } }

async function download(directory: string, job: GenerationJob, url: string, index: number) {
  // The temporary result URL carries its own access; only the two API hosts receive the key.
  const response = await fetch(url)
  if (!response.ok || !response.body) throw new Error(`下载失败：HTTP ${response.status}`)
  const formats: Record<string, string> = { 'image/jpeg': '.jpg', 'image/png': '.png', 'image/webp': '.webp', 'video/mp4': '.mp4', 'video/quicktime': '.mov' }
  const suffix = formats[response.headers.get('content-type')?.split(';')[0] ?? '']
    || extname(new URL(url).pathname) || (job.input.kind === 'image' ? '.png' : '.mp4')
  const file = join(directory, `${job.id}-${index + 1}${suffix}`)
  await pipeline(response.body, createWriteStream(file))
  return file
}

export async function runEvoLink(open: OpenProject, job: GenerationJob, action: 'confirm' | 'status', guard: CreationGuard): Promise<Result> {
  const remote = { ...job.remote }
  const submit = job.status === 'draft' && action === 'confirm'
  let status: Result['status'] = submit ? 'draft' : 'submitted'
  if (!submit && !remote.taskId) return { status: 'unknown', error: '缺少 EvoLink 原任务编号，请核对账号记录' }
  const key = process.env.EVOLINK_API_KEY?.trim()
  if (!key) return { status, error: '请设置 EVOLINK_API_KEY 后重新启动 Oneiron' }
  const headers = { Authorization: `Bearer ${key}` }
  let operation = '上传参考素材'
  try {
    if (submit) {
      let request
      try { request = evoRequest(job.input, open.project.assets, dirname(open.entry.file)) }
      catch (error) { return { status, error: (error as Error).message } }
      const { command, references, body } = request
      const media: Record<string, string[]> = {}
      for (const { name, file } of references) {
        const form = new FormData()
        form.set('file', await openAsBlob(file), basename(file))
        guard()
        const response = await fetch(upload, { method: 'POST', headers, body: form })
        if (!response.ok) return { status, error: `EvoLink 上传失败：HTTP ${response.status}` }
        const { success, data } = await response.json() as { success: boolean; data?: { file_url?: string } }
        if (!success || !data?.file_url) return { status, error: 'EvoLink 未返回参考素材地址' }
        ;(media[name] ??= []).push(data.file_url)
      }
      operation = '提交生成'
      guard()
      status = 'unknown'
      const response = await fetch(api + command, { method: 'POST', headers: { ...headers, 'Content-Type': 'application/json' },
        body: JSON.stringify(body(media)) })
      if (!response.ok) {
        if (response.status >= 400 && response.status < 500 && response.status !== 408) status = 'failed'
        return { status, error: `EvoLink 提交失败：HTTP ${response.status}` }
      }
      const task = await response.json() as Task
      if (!task.id) return { status, error: 'EvoLink 未返回任务编号，请核对账号记录' }
      remote.taskId = task.id
      reportPercent(remote, task.progress)
      if (task.status === 'failed') return { status: 'failed', remote, error: `EvoLink 生成失败：${task.error?.code ?? '请核对原任务'}` }
      return { status: 'submitted', remote }
    }
    operation = '查询原任务'
    guard()
    const response = await fetch(`${api}/tasks/${encodeURIComponent(remote.taskId)}`, { headers })
    if (!response.ok) return { status, error: `EvoLink 查询失败：HTTP ${response.status}` }
    const task = await response.json() as Task
    if (task.id !== remote.taskId || task.type && task.type !== job.input.kind) return { status, error: 'EvoLink 回执与原任务不符' }
    if (task.status === 'failed') return { status: 'failed', remote, error: `EvoLink 生成失败：${task.error?.code ?? '请核对原任务'}` }
    reportPercent(remote, task.progress)
    if (task.status !== 'completed') return { status, remote }
    if (!task.results?.length || (job.input.kind === 'video' && task.results.length !== 1)) {
      return { status, error: '请核对 EvoLink 原任务的交付文件' }
    }
    remote.ready = 'true'
    const results = [...new Set(task.results)]
    if (results.length > 1) remote.count = String(results.length)
    else delete remote.count
    if (action === 'status') return { status, remote }
    operation = '取回原件'
    const directory = await downloadDirectory(open, 'evolink')
    const files: string[] = []
    for (const [index, url] of results.entries()) {
      guard()
      files.push(await download(directory, job, url, index))
    }
    return { status, remote, files }
  } catch {
    // Do not publish request bodies, credentials or time-limited result URLs in job errors.
    return { status, remote, error: `EvoLink ${operation}中断${status === 'unknown' ? '，请核对账号记录' : ''}` }
  }
}
