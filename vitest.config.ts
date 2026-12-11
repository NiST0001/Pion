import { defineConfig } from 'vitest/config'
import { version } from './package.json'
import { TEST_FILE_PATTERNS } from './tests/test-files'

export default defineConfig({
  define: { __PION_APP_VERSION__: JSON.stringify(version) },
  test: {
    environment: 'node',
    include: TEST_FILE_PATTERNS,
    restoreMocks: true,
    clearMocks: true,
    // Windows 上进程启动与文件系统明显更慢，5s 默认值会误杀正常用例
    testTimeout: 30_000,
    hookTimeout: 30_000,
    coverage: {
      provider: 'v8',
      reporter: ['text', 'html', 'lcov'],
      reportsDirectory: 'coverage',
      include: ['src/{shared,main,host}/**/*.ts'],
      exclude: ['**/*.d.ts']
    }
  }
})
