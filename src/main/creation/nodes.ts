import type { CreationNode, CreationProject, MediaKind, NodeFolder } from '../../shared/creation'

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
    if (folder?.kind !== 'folder') throw new Error('请重新选择文件夹')
    id = folder.folderId
  }
  if (parent) item.folderId = parent
  else delete item.folderId
}

const defaults: Record<MediaKind, CreationNode['settings']> = {
  image: { provider: 'codex' }, video: { provider: 'evolink' }, audio: { provider: 'local', mode: 'music' }
}

// One gesture, including any committed text preceding it, is one project edit.
export function editNodes(project: CreationProject, edits: unknown) {
  if (!Array.isArray(edits) || !edits.length) throw new Error('请选择节点操作')
  const nodes = project.nodes ??= []
  const folders = project.nodeFolders ?? []
  const items = new Map<string, Item>([...nodes, ...folders].map(item => [item.id, item]))
  for (const edit of edits as Edit[]) {
    const { op, id, kind, x, y } = edit
    if (op === 'add') {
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
}
