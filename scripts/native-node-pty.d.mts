export interface NativeNodePtyIdentity {
  version: string
  modules: string
  platform: 'linux' | 'darwin' | 'win32'
  arch: 'x64' | 'arm64'
  sha256: string
}
export interface NativeNodePtyOptions {
  addonRoot: string
  identity: NativeNodePtyIdentity
  manifestSha256?: string
}
export interface NativeNodePtyManifest {
  schemaVersion: 1
  node: NativeNodePtyIdentity
  packageVersion: string
  entry: 'lib/index.js'
  nativeDirectory: string
  files: Array<{ path: string; size: number; sha256: string; executable: boolean }>
}
export function validateNodePtyIdentity(identity: unknown, expected?: NativeNodePtyIdentity): NativeNodePtyIdentity
export function validateNodePtyExecutable(executable: string, platform: NativeNodePtyIdentity['platform']): string
export function validateNodePtyManifest(manifest: unknown, expected: NativeNodePtyIdentity): NativeNodePtyManifest
export function checkNativeNodePty(options: NativeNodePtyOptions): Promise<{
  entry: string; nativeDirectory: string; manifestSha256: string; identity: NativeNodePtyIdentity
}>
export function createNativeNodePtyLoader(options: NativeNodePtyOptions & { nodeExecutable: string }): () => Promise<typeof import('node-pty')>
export function probeNodePtyNode(options: { executable: string; platform: NativeNodePtyIdentity['platform']; arch: NativeNodePtyIdentity['arch'] }): Promise<NativeNodePtyIdentity>
export function prepareNativeNodePty(options: { sourceRoot: string; addonRoot: string; manifest: string; identity: NativeNodePtyIdentity }): ReturnType<typeof checkNativeNodePty>
