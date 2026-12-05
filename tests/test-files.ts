import { globSync } from 'node:fs'

// The native Node fixtures use node:test. Keep both Vitest runners on the same unit suites.
export const TEST_FILE_PATTERNS = ['tests/unit/**/*.test.ts']

export function discoverTestFiles(root = process.cwd()): string[] {
  return [...globSync(TEST_FILE_PATTERNS, { cwd: root })]
    .map(file => file.replaceAll('\\', '/'))
    .sort()
}
