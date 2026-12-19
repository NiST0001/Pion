import { mkdir, mkdtemp, readFile, readdir, rename, rm, stat, truncate, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, extname, join } from 'node:path'
import { expect, it, onTestFinished } from 'vitest'
import { packProject, unpackProject } from '../../../../src/main/creation/archive'
import { CreationProjects } from '../../../../src/main/creation/projects'
import { PACKAGE_EXT, PROJECT_EXT, type CreationProject, type OpenProject } from '../../../../src/shared/creation'

async function fixture() {
  const parent = await mkdtemp(join(tmpdir(), 'oneiron-archive-'))
  onTestFinished(() => rm(parent, { recursive: true, force: true }))
  const root = join(parent, '原工程')
  const file = join(parent, `短片${PACKAGE_EXT}`)
  const entry = join(root, `短片${PROJECT_EXT}`)
  await mkdir(join(root, 'originals'), { recursive: true })
  const project: CreationProject = {
    version: 1, id: 'original', name: '短片', revision: 4, updatedAt: 10,
    assets: ['v1', 'v2'].map(id => ({
      id, kind: 'video', name: '成片', path: `originals/${id}-导出.mp4`, tags: ['初稿'], folder: '镜头',
      updatedAt: 9, thumbnail: 'private-preview.jpg', waveform: [0.2, 0.7], jobId: `task-${id}`
    })),
    types: [{ id: 'role', name: '角色', fields: [{ name: '服装', kind: 'text' }] }],
    entities: [{ id: 'a', name: '小明', typeId: 'role', description: '主角', values: { 服装: '红色' },
      assetIds: ['v2'], variants: [{ id: 'winter', name: '冬装', assetIds: ['v1'] }], updatedAt: 7 }],
    sequences: [{ id: 's', name: '开场', width: 1920, height: 1080, fps: 24, fpsDen: 1, sampleRate: 48000,
      updatedAt: 10, tracks: [{ id: 't', name: '视频', kind: 'aiVideo', start: 0, duration: 360, clips: [],
        versions: ['v1', 'v2'], selectedId: 'v2', shots: [{ id: 'shot', start: 0, prompt: '远景' }] }] }],
    jobs: ['v1', 'v2'].map(id => ({ id: `task-${id}`, createdAt: 8, status: 'done', outputId: id,
      input: { kind: 'video', provider: 'dreamina', prompt: '远景', assetIds: [], sequenceId: 's', trackId: 't' },
      origin: 'private-session', remote: { id: 'private-handle' } }))
  }
  const data = [Buffer.alloc(2 * 1024 * 1024 + 11, 0xa5), Buffer.from([0, 255, 10, 7])]
  for (const [i, asset] of project.assets.entries()) await writeFile(join(root, asset.path), data[i])
  await writeFile(join(root, 'private-preview.jpg'), 'private-cache')
  await writeFile(join(root, 'unused.mov'), 'private-unlisted')
  await writeFile(entry, JSON.stringify(project))
  const open: OpenProject = { entry: { file: entry, id: project.id, name: project.name, openedAt: 11 }, project }
  return { open, file, parent, data }
}

it('按工程清单往返多块原件、各版镜头和实体定义，副本独立且省去预览与本机身份', async () => {
  const { open, file, parent, data } = await fixture()
  const project = open.project
  project.libraryTags = ['日出']
  project.tagColors = { 日出: '#FFAABB' }
  await writeFile(open.entry.file, JSON.stringify(project))
  await packProject(open, file)
  expect((await readFile(file)).includes('private-')).toBe(false)
  expect(JSON.parse(await readFile(open.entry.file, 'utf8'))).toEqual(project)
  const ids = new Set([project.id])
  for (let copy = 0; copy < 2; copy++) {
    const entry = await unpackProject(file, parent)
    expect(dirname(dirname(entry))).toBe(parent)
    expect(extname(entry)).toBe(PROJECT_EXT)
    const result: CreationProject = JSON.parse(await readFile(entry, 'utf8'))
    expect(ids.has(result.id)).toBe(false)
    ids.add(result.id)
    expect(result).toMatchObject({ types: project.types, entities: project.entities, sequences: project.sequences,
      libraryTags: project.libraryTags, tagColors: project.tagColors })
    expect(result.jobs.map(job => job.outputId)).toEqual(['v1', 'v2'])
    for (const [i, asset] of result.assets.entries()) {
      expect(asset).not.toHaveProperty('thumbnail')
      expect(asset).not.toHaveProperty('waveform')
      expect(asset.path).toBe(`assets/文件夹/镜头/${asset.id}-导出.mp4`)
      expect((await readFile(join(dirname(entry), asset.path))).equals(data[i])).toBe(true)
    }
  }
  await expect(packProject(open, file)).rejects.toMatchObject({ code: 'EEXIST' })
  for (const [i, asset] of project.assets.entries()) {
    expect((await readFile(join(dirname(open.entry.file), asset.path))).equals(data[i])).toBe(true)
  }
})

it('工程副本和工程包保留重连前的参考原件，只有整目录移动延续原提交与报价', async () => {
  const { open, file, parent, data } = await fixture()
  const { project, entry } = open
  const first = project.assets[0], second = project.jobs[1]
  const frozen = { ...first, path: 'originals/old.mov' }
  await writeFile(join(dirname(entry.file), frozen.path), 'first cut')
  second.references = [frozen]
  second.input.assetIds = [first.id]
  second.input.entities = [{ entityId: 'a', variantId: 'deleted' }, { entityId: 'a', variantId: 'winter' }]
  for (const status of ['draft', 'quoted', 'submitted', 'unknown'] as const) {
    project.jobs.push({ ...second, id: `private-${status}`, status, quote: 'private-price', outputId: undefined,
      references: [{ ...first, path: 'originals/missing.mp4' }] })
  }
  await writeFile(entry.file, JSON.stringify(project))
  const projects = new CreationProjects(join(parent, 'profile'))
  await projects.register(entry.file)
  const copy = await projects.copy(project.id, parent, '副本')
  await packProject(open, file)
  expect((await readFile(file)).includes('private-')).toBe(false)
  const unpacked = await projects.register(await unpackProject(file, parent))
  for (const { entry, project: target } of [copy, unpacked]) {
    expect(target.id).not.toBe(project.id)
    expect(target.jobs).toHaveLength(2)
    expect(JSON.stringify(target.jobs)).not.toContain('private-')
    const [producer, result] = target.jobs
    expect(producer.id).not.toBe(first.jobId)
    expect(target.assets[0].jobId).toBe(producer.id)
    expect(result.input.entities).toEqual([{ entityId: 'a', variantId: 'winter' }])
    const [ref] = result.references!
    expect(ref).toMatchObject({ id: first.id, jobId: producer.id })
    expect(ref.path).not.toBe(target.assets[0].path)
    expect(await readFile(join(dirname(entry.file), ref.path), 'utf8')).toBe('first cut')
    expect((await readFile(join(dirname(entry.file), target.assets[0].path))).equals(data[0])).toBe(true)
  }
  const moved = join(parent, '新位置')
  await rename(dirname(entry.file), moved)
  expect((await projects.register(join(moved, basename(entry.file)), project.id)).project).toEqual(project)
})

it('从后续任务的原件快照恢复已退出素材库的生成版本，嵌套序列和模板可独立解包', async () => {
  const { open, file, parent, data } = await fixture()
  const { assets, jobs, sequences } = open.project
  const take = assets.shift()!
  delete jobs[0].outputId
  jobs[1].input.assetIds = [take.id]
  jobs[1].references = [take]
  const other = { ...take, jobId: undefined, path: 'originals/relinked.mp4' }
  await writeFile(join(dirname(open.entry.file), other.path), 'another film')
  jobs.splice(1, 0, { id: 'other', status: 'done', createdAt: 6, input: jobs[1].input, references: [other] })
  sequences.push({ ...sequences[0], id: 'edit', tracks: [], directorTemplates: [{ name: '夜景', fields: { 光照: '背光' } }],
    compositions: [{ id: 'group', name: '主镜', start: 12, duration: 24, angles: [{ id: 'a', sequenceId: 's', offset: 6 }],
      cuts: [{ at: 0, angleId: 'a' }], audioId: 'a' }] })
  await packProject(open, file)
  await rm(dirname(open.entry.file), { recursive: true })
  const restored = await new CreationProjects(join(parent, 'fresh')).register(await unpackProject(file, parent))
  const [producer, prior, consumer] = restored.project.jobs
  const ref = consumer.references![0]
  expect(prior.references![0].jobId).toBeUndefined()
  expect(await readFile(join(dirname(restored.entry.file), prior.references![0].path), 'utf8')).toBe('another film')
  expect(producer.outputId).toBe(take.id)
  expect(restored.project.assets.find(asset => asset.id === take.id)).toEqual(ref)
  expect(ref.jobId).toBe(producer.id)
  expect(ref.thumbnail).toBeUndefined()
  expect((await readFile(join(dirname(restored.entry.file), ref.path))).equals(data[0])).toBe(true)
  expect(restored.project.sequences).toEqual(sequences)
})

it('读取仅含素材记录的旧 V1 工程包，丢弃旧版携带的待提交任务', async () => {
  const { open, file, parent, data } = await fixture()
  const record = (bytes: Buffer) => {
    const size = Buffer.alloc(8)
    size.writeBigUInt64LE(BigInt(bytes.length))
    return Buffer.concat([size, bytes])
  }
  open.project.jobs[1].status = 'draft'
  const manifest = Buffer.from(JSON.stringify(open.project))
  await writeFile(file, Buffer.concat([Buffer.from('ONEIRONPACK/1\n'), record(manifest), ...data.map(record)]))
  const entry = await unpackProject(file, parent)
  const result: CreationProject = JSON.parse(await readFile(entry, 'utf8'))
  expect(result.jobs.map(job => job.outputId)).toEqual(['v1'])
  expect(result.assets[1].jobId).toBeUndefined()
  expect(await readFile(join(dirname(entry), result.assets[1].path))).toEqual(data[1])
})

it('素材缺失或包尾截断时保留原工程，省去未完成的工程和归档', async () => {
  const { open, file, parent } = await fixture()
  await packProject(open, file)
  await truncate(file, (await stat(file)).size - 1)
  const before = await readdir(parent)
  await expect(unpackProject(file, parent)).rejects.toThrow('不完整')
  open.project.assets[1].path = 'originals/missing.mp4'
  await expect(packProject(open, join(parent, `新副本${PACKAGE_EXT}`))).rejects.toMatchObject({ code: 'ENOENT' })
  expect(await readdir(parent)).toEqual(before)
})
