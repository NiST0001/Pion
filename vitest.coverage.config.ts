import { defineConfig } from 'vitest/config'
import { version } from './package.json'
import { discoverTestFiles } from './tests/test-files'

export default defineConfig({
  test: {
    // Each file has its own mocks/hooks and its own raw V8 merge group. Vitest
    // converts each project to Istanbul before merging the final coverage map,
    // avoiding both shared-suite pollution and cross-file V8 range-tree merging.
    // Inline configs deliberately do not extend this project-list config.
    projects: discoverTestFiles().map(file => ({
      define: { __PION_APP_VERSION__: JSON.stringify(version) },
      test: {
        name: file,
        environment: 'node',
        include: [file],
        pool: 'threads',
        restoreMocks: true,
        clearMocks: true,
        testTimeout: 30_000,
        hookTimeout: 30_000
      }
    })),
    maxWorkers: 2,
    coverage: {
      provider: 'v8',
      reporter: ['text', 'html', 'lcov'],
      reportsDirectory: 'coverage',
      include: ['src/{shared,main,host}/**/*.ts'],
      exclude: ['**/*.d.ts'],
      thresholds: {
        statements: 15,
        branches: 12,
        functions: 10,
        lines: 17
      }
    }
  }
})
