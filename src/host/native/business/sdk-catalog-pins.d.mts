export function checkSdkCatalog(
  roots: { codingRoot: string; aiRoot: string },
  expectedVersion?: string,
  readBytes?: (path: string) => Promise<Buffer>
): Promise<Record<'all' | 'config' | 'composer' | 'json' | 'text', string>>
