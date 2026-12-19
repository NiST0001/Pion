import { randomUUID } from 'node:crypto'
import type { CreationNode, CreationProject, MediaKind, NodeFolder } from '../../shared/creation'
import { assetLayout, canvasFolder, defaultCanvas, linkAsset, nodeOutput } from './folders'

const canvasOf = (item: Item) => item.canvasId ?? defaultCanvas.id

export function findNode(project: CreationProject, id: unknown) {
  const node = project.nodes?.find(n => n.id === id)
  if (!node) throw new Error('请重新选择节点')
  return node
}

// Outputs come from the job ledger, outside the undo stack. A pinned library asset
// wins until the author switches back to automatic output. Submission order, not
// the order of downloads, determines the newest delivered take.
export function nodeOutputs(project: CreationProject): Record<string, string> {
  if (!project.nodes?.length) return {}
  const delivered = new Map<string, string>()
  for (const job of project.jobs) {
    if (job.nodeId && job.status === 'done' && job.outputId) delivered.set(job.nodeId, job.outputId)
  }
  return Object.fromEntries(project.nodes.map(n => [n.id, n.assetId ?? delivered.get(n.id) ?? '']))
}

export function nodeInputs(project: CreationProject, node: CreationNode) {
  const outputs = nodeOutputs(project)
  const assets = new Map(project.assets.map(a => [a.id, a]))
  return node.inputs.map((id, i) => {
    const asset = assets.get(outputs[id])
    if (!asset) throw new Error(`第 ${i + 1} 路输入还没有输出，请先生成或选用素材`)
    return asset
  })
}

function connect(nodes: CreationNode[], target: CreationNode, source: CreationNode) {
  if (canvasOf(source) !== canvasOf(target)) throw new Error('请选择同一画布的节点')
  if (target.inputs.includes(source.id)) throw new Error('这两个节点已连接')
  if (target.kind === 'image' && source.kind !== 'image') throw new Error('图像节点接收图像参考')
  if (target.kind === 'audio' && source.kind === 'image') throw new Error('音频节点接收音频或有声视频')
  const inputs = new Map(nodes.map(n => [n.id, n.inputs]))
  const ancestors = new Set([source.id])
  for (const id of ancestors) {
    if (id === target.id) throw new Error('请选择其他节点，连线会形成循环')
    for (const parent of inputs.get(id) ?? []) ancestors.add(parent)
  }
  target.inputs.push(source.id)
}

type Item = CreationNode | NodeFolder
type Edit = Partial<Omit<CreationNode, 'kind'>> & { op: string; id: string; kind?: Item['kind']; from?: string }

function displayName(name: string | undefined) {
  const title = name?.trim()
  if (!title) throw new Error('请输入名称')
  return title
}

function place(item: Item, parent: string | undefined, items: Map<string, Item>) {
  for (let id = parent; id;) {
    if (id === item.id) throw new Error('文件夹无法移入自身或其子文件夹')
    const folder = items.get(id)
    if (folder?.kind !== 'folder' || canvasOf(folder) !== canvasOf(item)) throw new Error('请选择同一画布的文件夹')
    id = folder.folderId
  }
  if (parent) item.folderId = parent
  else delete item.folderId
}

function editCanvas(project: CreationProject, { op, id, name, from }: Edit, items: Map<string, Item>) {
  const canvases = project.nodeCanvases ??= [{ ...defaultCanvas }]
  const index = canvases.findIndex(c => c.id === id)
  if (op === 'canvas.add') {
    if (!id || index >= 0) throw new Error('画布编号重复')
    if (from !== undefined && !canvases.some(c => c.id === from)) throw new Error('请重新选择画布')
    canvases.push({ id, name: displayName(name) })
    if (from === undefined) return
    const folder = canvasFolder(from)
    for (const asset of project.assets) {
      if (asset.folderId === folder || asset.links?.includes(folder)) linkAsset(asset, canvasFolder(id))
    }
    // Allocate all identities first: folder parents and upstream inputs can appear in any order.
    const source = [...items.values()].filter(item => canvasOf(item) === from)
    const ids = new Map(source.map(item => [item.id, randomUUID()]))
    for (const item of source) {
      const copy = structuredClone(item)
      copy.canvasId = id
      copy.id = ids.get(item.id)!
      if (item.folderId) copy.folderId = ids.get(item.folderId)
      if (copy.kind === 'folder') (project.nodeFolders ??= []).push(copy)
      else {
        delete copy.audioOutputs
        copy.inputs = copy.inputs.map(key => ids.get(key)!)
        project.nodes!.push(copy)
      }
      items.set(copy.id, copy)
    }
    return
  }
  if (index < 0) throw new Error('请重新选择画布')
  if (op === 'canvas.rename') {
    canvases[index].name = displayName(name)
    return
  }
  canvases.splice(index, 1)
  if (!canvases.length) canvases.push({ id: randomUUID(), name: defaultCanvas.name })
  for (const [key, item] of items) if (canvasOf(item) === id) items.delete(key)
  project.nodes = project.nodes!.filter(n => items.has(n.id))
  if (project.nodeFolders) project.nodeFolders = project.nodeFolders.filter(f => items.has(f.id))
}

const defaults: Record<MediaKind, CreationNode['settings']> = {
  image: { provider: 'codex' }, video: { provider: 'evolink' }, audio: { provider: 'local', mode: 'music' }
}

// One gesture, including any committed text preceding it, is one project edit.
export function editNodes(project: CreationProject, edits: unknown) {
  if (!Array.isArray(edits) || !edits.length) throw new Error('请选择节点操作')
  project.nodes ??= []
  const previous = [...project.nodes]
  const items = new Map<string, Item>([...project.nodes, ...(project.nodeFolders ?? [])].map(item => [item.id, item]))
  for (const edit of edits as Edit[]) {
    const { op, id, kind, x, y } = edit
    if (op === 'canvas.add' || op === 'canvas.rename' || op === 'canvas.remove') {
      editCanvas(project, edit, items)
      continue
    }
    const nodes = project.nodes
    const folders = project.nodeFolders ?? []
    if (op === 'add') {
      const canvases = project.nodeCanvases ?? [defaultCanvas]
      const canvasId = edit.canvasId ?? canvases[0].id
      if (!canvases.some(c => c.id === canvasId)) throw new Error('请重新选择画布')
      if (!id || items.has(id)) throw new Error('节点编号重复')
      if (typeof x !== 'number' || typeof y !== 'number') throw new Error('请选择节点位置')
      let item: Item
      if (kind === 'folder') {
        item = { id, kind, x, y, name: displayName(edit.name) }
        folders.push(item)
        project.nodeFolders = folders
      } else {
        if (kind !== 'image' && kind !== 'video' && kind !== 'audio') throw new Error('请选择图像、视频或音频节点')
        item = { id, kind, x, y, prompt: '', inputs: [], settings: { ...defaults[kind] } }
        if (edit.name !== undefined) item.name = displayName(edit.name)
        nodes.push(item)
      }
      if (canvasId !== defaultCanvas.id) item.canvasId = canvasId
      place(item, edit.folderId, items)
      items.set(id, item)
      continue
    }
    const node = items.get(id)
    if (!node) throw new Error('请重新选择节点或文件夹')
    switch (op) {
      case 'move':
        if (typeof x !== 'number' || typeof y !== 'number') throw new Error('请选择节点位置')
        Object.assign(node, { x, y })
        if (edit.width !== undefined && edit.height !== undefined) Object.assign(node, { width: edit.width, height: edit.height })
        break
      case 'remove':
        items.delete(id)
        if (node.kind === 'folder') {
          folders.splice(folders.indexOf(node), 1)
          for (const child of items.values()) if (child.folderId === id) place(child, node.folderId, items)
        } else {
          nodes.splice(nodes.indexOf(node), 1)
          for (const n of nodes) n.inputs = n.inputs.filter(input => input !== id)
        }
        break
      case 'connect': connect(nodes, findNode(project, id), findNode(project, edit.from)); break
      case 'disconnect': {
        const target = findNode(project, id)
        target.inputs = target.inputs.filter(input => input !== edit.from)
        break
      }
      case 'set':
        if (edit.name !== undefined) node.name = displayName(edit.name)
        if (edit.folderId !== undefined) place(node, edit.folderId, items)
        if (node.kind === 'folder') break
        if (edit.prompt !== undefined) node.prompt = edit.prompt
        if (edit.settings) node.settings = edit.settings
        if (edit.assetId !== undefined) {
          if (!edit.assetId) delete node.assetId
          else {
            if (!project.assets.some(a => a.id === edit.assetId && a.kind === node.kind)) throw new Error('请选择与节点类型相同的素材')
            node.assetId = edit.assetId
          }
        }
        break
      default: throw new Error('请选择节点操作')
    }
  }
  const removed = new Set(previous.filter(n => !items.has(n.id)).map(n => n.id))
  if (!removed.size) return
  const layout = assetLayout({ ...project, nodes: previous })
  const retired = new Set<string>()
  project.jobs = project.jobs.filter(job => {
    if (!job.nodeId || !removed.has(job.nodeId)) return true
    if (job.status === 'submitted' || job.status === 'unknown') throw new Error('节点还有待取回或待核对的任务，请完成后再删除')
    retired.add(job.id)
    return false
  })
  for (const asset of project.assets) if (asset.jobId && retired.has(asset.jobId)) delete asset.jobId
  const canvases = project.nodeCanvases ?? [defaultCanvas]
  if (project.retainedOutputs) project.retainedOutputs = project.retainedOutputs.filter(o => canvases.some(c => c.id === o.canvasId))
  for (const node of previous) {
    if (!removed.has(node.id) || !canvases.some(c => c.id === canvasOf(node))) continue
    const id = nodeOutput(node.id)
    if (!project.assets.some(a => a.folderId === id || a.links?.includes(id))) continue
    const name = layout.tree.find(t => t.id === id)!.name
    ;(project.retainedOutputs ??= []).push({ id, name, canvasId: canvasOf(node) })
  }
}
