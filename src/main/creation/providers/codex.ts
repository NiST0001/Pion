import { dirname } from 'node:path'
import { ModelRuntime } from '@earendil-works/pi-coding-agent'
import { describeAgentSdkPaths } from '../../../host/agent-sdk-paths'
import type { CreationGuard, GenerationJob, OpenProject } from '../../../shared/creation'
import { codexPath } from '../folders'
import { generateImageFile } from '../../agent/image-generation'

/** The caller confirms the resolved prompt and ordered assets before dispatch. */
export async function runCodex(open: OpenProject, job: GenerationJob, agentDir: string, guard?: CreationGuard): Promise<string> {
  guard?.()
  const { input } = job
  if (input.provider !== 'codex' || input.kind !== 'image') throw new Error('Codex Images 仅接受图像任务')
  const references = input.assetIds.map(id => {
    const asset = open.project.assets.find(item => item.id === id)
    if (asset?.kind !== 'image') throw new Error(`找不到工程参考图片：${id}`)
    return asset.path
  })
  const { path, warning } = await generateImageFile({
    cwd: dirname(open.entry.file),
    async getAuth(overrides) {
      // Transport calls this after validating the target, settings and private reference snapshots.
      guard?.()
      const paths = describeAgentSdkPaths(agentDir)
      const runtime = await ModelRuntime.create({ authPath: paths.auth, modelsPath: paths.models,
        modelsStorePath: paths.modelsStore, allowModelNetwork: false, refreshOnCreate: false })
      try { return await runtime.getAuth('openai-codex', overrides) }
      finally {
        await runtime.settleCredentialWrites()
        guard?.()
      }
    }
  }, {
    path: codexPath(open.project, job), prompt: input.prompt, referenced_image_paths: references,
    model: input.model, size: input.size, quality: input.quality
  })
  if (warning) console.warn('[oneiron]', warning)
  return path
}
