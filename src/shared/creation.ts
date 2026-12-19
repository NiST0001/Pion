// Oneiron project data. Media paths are relative to the directory containing the entry file.
export const PROJECT_EXT = '.oneironproj'
export const PACKAGE_EXT = '.oneironpack'
export type MediaKind = 'image' | 'video' | 'audio'
export interface Asset {
  id: string; name: string; kind: MediaKind; path: string; updatedAt: number
  tags: string[]; folder: string; folderId?: string; links?: string[]
  width?: number; height?: number; duration?: number; fps?: number
  videoDecoder?: 'libvpx-vp9' | 'libvpx'
  color?: { primaries: string; transfer: string; matrix: string; range: string }
  audioStreams?: number; previewKey?: string; thumbnail?: string; waveform?: number[]; waveforms?: (number[] | null)[]; jobId?: string
}
export interface EntityField { name: string; kind: 'text' | 'longText' | 'number' | 'choice' | 'color' | MediaKind; options?: string[] }
export interface EntityType { id: string; name: string; fields: EntityField[] }
export interface EntityLook {
  description: string; values: Record<string, string | number>; assetIds: string[]; coverId?: string; voice?: string
}
export interface Variant extends Partial<EntityLook> { id: string; name: string }
export interface CreationEntity extends EntityLook {
  id: string; name: string; typeId: string; variants: Variant[]; updatedAt: number; links?: string[]
}
export interface EntityRef { entityId: string; variantId?: string }
export type VisualProvider = 'jimeng-novel' | 'evolink'
// Catalog values are request options, scoped to one provider/model and output mode.
export interface VisualModelSpec {
  provider?: VisualProvider; model: string; mode: string; name?: string; family?: string
  ratios?: string[]; resolutions?: string[]; qualities?: string[]; sizes?: string[]; efforts?: string[]
  durations?: number[]; generateAudio?: boolean; seedRange?: [number, number]
  options?: Record<string, string[]>
  defaults?: Record<string, string>; labels?: Record<string, string>
  conflicts?: [string, string, string, string][] // two mutually exclusive key/value pairs
  references?: { min: number; max?: number; types: { mediaType: string; min: number; max?: number }[]; requireAnyOfTypes?: string[] }
}
export interface GenerationInput {
  // 'dreamina' identifies historical canvas jobs only.
  kind: MediaKind; provider: 'codex' | VisualProvider | 'local' | 'dreamina'; prompt: string; model?: string; size?: string; quality?: string
  effort?: string; seed?: number; generateAudio?: boolean; options?: Record<string, string>
  assetIds: string[]; entities?: EntityRef[]; duration?: number; ratio?: string; resolution?: string; voice?: string
  sequenceId?: string; trackId?: string; mode?: 'references' | 'animatic' | 'music' | 'tts' | 'sfx'; cueSheet?: string
}
export interface NodeCanvas { id: string; name: string }
interface CanvasItem {
  id: string; x: number; y: number; width?: number; height?: number
  canvasId?: string; folderId?: string; name?: string
}
export interface NodeFolder extends CanvasItem { kind: 'folder'; name: string }
export interface CreationNode extends CanvasItem {
  kind: MediaKind
  inputs: string[]; prompt: string; assetId?: string
  audioOutputs?: { assetId: string; createdAt: number }[]
  settings: Pick<GenerationInput, 'provider' | 'model' | 'size' | 'quality' | 'duration' | 'ratio' | 'resolution'
    | 'generateAudio' | 'options' | 'effort' | 'mode'> & { modelSpec?: VisualModelSpec }
}
export interface GenerationJob {
  clipName?: string
  pendingPng?: string
  nodeId?: string; canvasId?: string
  id: string; createdAt: number; input: GenerationInput; status: 'draft' | 'quoted' | 'submitted' | 'done' | 'failed' | 'unknown'
  draft?: Pick<GenerationInput, 'prompt' | 'assetIds'>
  references?: Asset[]; outputId?: string; outputIds?: string[]; quote?: string; error?: string; origin?: string; remote?: Record<string, string>
}
// Positions and lengths are integer sequence frames. A retimed source offset can carry a subframe phase.
export interface Director { prompt: string; entities?: EntityRef[]; assetIds?: string[]; fields?: Record<string, string> }
export interface Keyframe extends Director { id: string; at: number; assetId: string; submit: boolean }
export interface Shot extends Director { id: string; start: number; name?: string }
export interface AudioCue { id: string; at: number; duration?: number; text: string; voice?: string; entity?: EntityRef; fields?: Record<string, string> }
export type AnimatedProperty = 'x' | 'y' | 'scale' | 'rotation' | 'opacity' | 'volume'
export interface EffectKey { at: number; value: number; ease?: 'hold' | 'linear' | 'smooth' }
export interface ClipEffect { kind: 'brightness' | 'contrast' | 'saturation' | 'blur' | 'grayscale'; value: number; enabled?: boolean; keys?: EffectKey[] }
export interface Caption { id: string; start: number; duration: number; text: string; color?: string; size?: number }
export interface Clip {
  id: string; name?: string; assetId: string; start: number; duration: number; offset: number; link?: string; stream?: number
  animation?: Partial<Record<AnimatedProperty, EffectKey[]>>; animationShift?: number; effects?: ClipEffect[]
  pan?: number; bass?: number; treble?: number; denoise?: boolean
  speed?: number; speedKeys?: { at: number; speed: number }[]
  transition?: { kind: 'dissolve' | 'pushLeft' | 'pushRight' | 'zoom'; duration: number; enabled?: boolean; elapsed?: number }
  blend?: 'normal' | 'screen' | 'multiply'
  grade?: { enabled?: boolean; lutId?: string; lift?: number; gamma?: number; gain?: number; temperature?: number; tint?: number; curve?: string
    shadows?: number[]; midtones?: number[]; highlights?: number[] }
  mask?: { enabled?: boolean; shape: 'ellipse' | 'box' | 'polygon'; x: number; y: number; width: number; height: number
    points?: { x: number; y: number }[]; feather?: number; invert?: boolean }
  key?: { enabled?: boolean; color: string; similarity: number; blend: number }
  x?: number; y?: number; scale?: number; rotation?: number; opacity?: number; volume?: number; fadeIn?: number; fadeOut?: number
  // Sliced fades retain their full spans. Tail zero marks a cut starting inside the original fade-out.
  fadeInElapsed?: number; fadeOutTail?: number
}
export type LaneKind = 'video' | 'audio'
// V1 generation descriptors remain valid for old projects and job targets.
export type TrackKind = LaneKind | 'image' | 'aiVideo' | 'aiAudio'
// Generation effects follow the cut across versions. Shared controls still belong to the lane.
export interface Track extends Pick<Clip, 'effects' | 'pan' | 'bass' | 'treble' | 'denoise'> {
  // Each generation owns its own cut, marks and versions. Only the lane owns switches.
  generations?: Track[]
  id: string; name: string; kind: TrackKind; clips: Clip[]; locked?: boolean; hidden?: boolean; muted?: boolean; solo?: boolean
  start: number; duration: number; director?: Director & { animaticAssetIds?: string[] }; shots?: Shot[]; frames?: Keyframe[]; model?: string; resolution?: string
  resultTiming?: Pick<Clip, 'offset' | 'speed'>
  headTrim?: { shots?: Shot[]; frames?: Keyframe[]; cues?: AudioCue[]; opening?: number }
  provider?: VisualProvider; ratio?: string; seed?: number; generateAudio?: boolean; options?: GenerationInput['options']
  modelSpec?: VisualModelSpec
  cues?: AudioCue[]; mode?: GenerationInput['mode']; versions?: string[]; selectedId?: string; preview?: boolean; linkedTrackId?: string
}
export interface Sequence {
  id: string; name: string; width: number; height: number; fps: number; fpsDen: number; sampleRate: number
  tracks: Track[]; updatedAt: number; coverId?: string; captions?: Caption[]
  bus?: { volume?: number; limit?: number; normalize?: boolean }
  directorTemplates?: { name: string; fields: Record<string, string> }[]
  compositions?: {
    id: string; name: string; start: number; duration: number; audioId?: string
    angles: { id: string; sequenceId: string; offset: number }[]
    cuts: { at: number; angleId: string }[]
  }[]
}
export interface CreationProject {
  version: 1; id: string; name: string; revision: number; updatedAt: number
  assets: Asset[]; types: EntityType[]; entities: CreationEntity[]; sequences: Sequence[]; jobs: GenerationJob[]
  retainedOutputs?: { id: string; canvasId: string; name: string }[]
  libraryFolders?: string[]
  folderLocations?: { id: string; parent: string; name: string }[]
  folderLinks?: { id: string; parent: string }[]
  libraryTags?: string[]
  tagColors?: Record<string, string>
  deletedAssets?: Pick<Asset, 'id' | 'name' | 'path' | 'jobId'>[]
  nodeCanvases?: NodeCanvas[]; nodes?: CreationNode[]; nodeFolders?: NodeFolder[]
}
export interface ProjectEntry { id: string; name: string; file: string; openedAt: number }
export interface OpenProject { entry: ProjectEntry; project: CreationProject }
export interface CreationSettings { installed: boolean; enabled: boolean; recentLimit: number }
export interface CreationActor { kind: 'session' | 'bot'; id: string; name: string }
export interface CreationCommand { op: string; args: Record<string, unknown> }
export type CreationGuard = () => void
export const creationInstalled = typeof __PION_CREATION__ === 'undefined' || __PION_CREATION__
declare const __PION_CREATION__: boolean
