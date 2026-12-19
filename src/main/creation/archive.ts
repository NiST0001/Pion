import { randomUUID } from 'node:crypto'
import { link, mkdir, mkdtemp, open, realpath, rm, unlink, type FileHandle } from 'node:fs/promises'
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { PACKAGE_EXT, PROJECT_EXT, type Asset, type CreationProject, type OpenProject } from '../../shared/creation'
import { writeAtomicJson } from '../atomic-json-file'
import { assetDirectories, diskName, primary } from './folders'
import { availableName, copyContents, createDirectories, original, reportItem, type ItemProgress } from './assets'

// V1: signature, UTF-8 project JSON, then originals in first-use order.
// Library files come first, followed by any additional originals pinned by completed jobs.
// Each record starts with its byte count (uint64 LE), including the JSON record.
const signature = Buffer.from('ONEIRONPACK/1\n')
const chunkSize = 1024 * 1024
const originals = 'assets'

function portableProject(source: CreationProject) {
  if (source.version !== 1) throw new Error('工程版本暂未支持')
  const { version, id, name, revision, updatedAt, types, entities, sequences, assets, jobs, retainedOutputs, libraryFolders, folderLocations, folderLinks, libraryTags, tagColors, nodeCanvases, nodes, nodeFolders } = copyContents(source)
  const files = new Map<string, Pick<Asset, 'name' | 'path'>>()
  const directories = assetDirectories({ ...source, assets })
  const names = new Map<string, Set<string>>()
  function store(asset: Asset) {
    const { path } = asset
    if (!files.has(path)) {
      const dir = directories.get(primary(asset)) ?? originals
      const used = names.get(dir) ?? new Set<string>()
      names.set(dir, used)
      const name = availableName(basename(path), used)
      files.set(path, { name, path: `${dir}/${name}` })
    }
    return files.get(path)!
  }
  const project: CreationProject = {
    version, id, name, revision, updatedAt, types, entities, sequences, jobs, retainedOutputs, libraryFolders, folderLocations, folderLinks, libraryTags, tagColors, nodeCanvases, nodes, nodeFolders,
    assets: assets.map(asset => ({ ...original(asset), ...store(asset) }))
  }
  for (const job of jobs) for (const ref of job.references ?? []) Object.assign(ref, store(ref))
  return { project, files }
}

function lengthPrefix(length: number): Buffer {
  const bytes = Buffer.allocUnsafe(8)
  bytes.writeBigUInt64LE(BigInt(length))
  return bytes
}

async function readExactly(file: FileHandle, bytes: Buffer): Promise<Buffer> {
  for (let offset = 0; offset < bytes.length;) {
    const { bytesRead } = await file.read(bytes, offset, bytes.length - offset, null)
    if (!bytesRead) throw new Error('工程包或素材文件不完整')
    offset += bytesRead
  }
  return bytes
}

async function readLength(file: FileHandle): Promise<number> {
  return Number((await readExactly(file, Buffer.allocUnsafe(8))).readBigUInt64LE())
}

async function copyBytes(source: FileHandle, output: FileHandle, size: number, buffer: Buffer): Promise<void> {
  while (size > 0) {
    const chunk = buffer.subarray(0, Math.min(size, buffer.length))
    await output.writeFile(await readExactly(source, chunk))
    size -= chunk.length
  }
}

export async function packProject(openProject: OpenProject, file: string, progress?: ItemProgress): Promise<void> {
  const { project, files } = portableProject(openProject.project)
  const root = await realpath(dirname(openProject.entry.file))
  const json = Buffer.from(JSON.stringify(project))
  const buffer = Buffer.allocUnsafe(chunkSize)
  const temporary = join(dirname(file), `${PACKAGE_EXT}.tmp-${randomUUID()}`)
  const output = await open(temporary, 'wx')
  try {
    try {
      await output.writeFile(Buffer.concat([signature, lengthPrefix(json.length)]))
      await output.writeFile(json)
      let completed = 0
      for (const [original, asset] of files) {
        reportItem(progress, completed++, files.size)
        const path = await realpath(resolve(root, original))
        const local = relative(root, path)
        if (isAbsolute(local) || local === '..' || local.startsWith(`..${sep}`)) throw new Error(`素材在工程目录外：${asset.name}`)
        const source = await open(path, 'r')
        try {
          const { size } = await source.stat()
          await output.writeFile(lengthPrefix(size))
          await copyBytes(source, output, size, buffer)
        } finally { await source.close() }
      }
      await output.sync()
    } finally { await output.close() }
    await link(temporary, file)
  } finally { await unlink(temporary) }
}

export async function unpackProject(file: string, directory: string, progress?: ItemProgress): Promise<string> {
  const source = await open(file, 'r')
  try {
    const header = await readExactly(source, Buffer.allocUnsafe(signature.length))
    if (!header.equals(signature)) throw new Error('请选择 Oneiron 工程包')
    const length = await readLength(source)
    if (length > (await source.stat()).size - signature.length - 8) throw new Error('工程清单不完整')
    const json = await readExactly(source, Buffer.allocUnsafe(length))
    const { project, files } = portableProject(JSON.parse(json.toString('utf8')))
    project.id = randomUUID()
    const name = diskName(basename(project.name)) || 'Oneiron'
    await mkdir(directory, { recursive: true })
    const root = await mkdtemp(join(resolve(directory), `${name}-`))
    try {
      await createDirectories(root, assetDirectories(project).values())
      const buffer = Buffer.allocUnsafe(chunkSize)
      let completed = 0
      for (const asset of files.values()) {
        reportItem(progress, completed++, files.size)
        const size = await readLength(source)
        const target = await open(join(root, asset.path), 'wx')
        try {
          await copyBytes(source, target, size, buffer)
          await target.sync()
        } finally { await target.close() }
      }
      const entry = join(root, `project${PROJECT_EXT}`)
      await writeAtomicJson(entry, project)
      return entry
    } catch (error) {
      await rm(root, { recursive: true, force: true })
      throw error
    }
  } finally { await source.close() }
}
