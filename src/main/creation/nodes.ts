import type { CreationNode, CreationProject, MediaKind } from '../../shared/creation'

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

type Edit = Partial<CreationNode> & { op: string; id: string; from?: string }
const defaults: Record<MediaKind, CreationNode['settings']> = {
  image: { provider: 'codex' }, video: { provider: 'evolink' }, audio: { provider: 'local', mode: 'music' }
}

// One gesture, including any committed text preceding it, is one project edit.
export function editNodes(project: CreationProject, edits: unknown) {
  if (!Array.isArray(edits) || !edits.length) throw new Error('请选择节点操作')
  const nodes = project.nodes ??= []
  for (const edit of edits as Edit[]) {
    const { op, id, kind, x, y } = edit
    if (op === 'add' || op === 'move') {
      if (typeof x !== 'number' || typeof y !== 'number') throw new Error('请选择节点位置')
      if (op === 'move') Object.assign(findNode(project, id), { x, y })
      else {
        if (!id || nodes.some(n => n.id === id)) throw new Error('节点编号重复')
        if (kind !== 'image' && kind !== 'video' && kind !== 'audio') throw new Error('请选择图像、视频或音频节点')
        nodes.push({ id, kind, x, y, prompt: '', inputs: [], settings: { ...defaults[kind] } })
      }
      continue
    }
    const node = findNode(project, id)
    switch (op) {
      case 'remove':
        nodes.splice(nodes.indexOf(node), 1)
        for (const n of nodes) n.inputs = n.inputs.filter(input => input !== id)
        break
      case 'connect': connect(nodes, node, findNode(project, edit.from)); break
      case 'disconnect': node.inputs = node.inputs.filter(input => input !== edit.from); break
      case 'set':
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
