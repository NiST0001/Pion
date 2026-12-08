export interface NativePtyLoaderOptions {
  addonRoot: string
  nodeExecutable: string
  manifestSha256?: string
}

export function createNativePtyLoader(options: NativePtyLoaderOptions): () => Promise<typeof import('node-pty')>
