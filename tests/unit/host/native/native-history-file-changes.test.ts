import { afterEach, expect, it, vi } from 'vitest'
import { captureHistoryFileChange, fileChangeForToolResult } from '../../../../src/host/native/conversation/history-file-changes'

function capture(cwd: string, path: string, name = 'write') {
  const message = { role: 'toolResult', isError: false }
  captureHistoryFileChange(cwd, {
    assistantEntryId: 'assistant', assistant: {}, userEntryId: 'user', name,
    call: { name, arguments: name === 'write' ? { path, content: 'text\r\n' } : { path } },
    result: { ...message, toolName: name, content: [], details: { diff: '-1 old\n+1 new' } }
  }, message)
  return fileChangeForToolResult(message)
}

afterEach(() => { vi.unstubAllGlobals() })

it('keeps in-project Windows edit/write paths in the original tool spelling', () => {
  vi.stubGlobal('process', Object.create(process, { platform: { value: 'win32' } }))
  for (const cwd of ['C:\\项目', '\\\\server\\share\\项目']) {
    for (const path of ['src\\file.txt', `${cwd}\\file.txt`, `${cwd.replaceAll('\\', '/')}/src/file.txt`]) {
      expect(capture(cwd, path)).toMatchObject({ path, userEntryId: 'user', additions: 2, diff: '+1 text\r\n+2 ' })
      expect(capture(cwd, path, 'edit')).toMatchObject({ path, kind: 'edit', additions: 1, deletions: 1 })
    }
    for (const path of [cwd, '..\\file.txt', 'src\\../file.txt', 'src/..\\file.txt', 'C:\\项目二\\file.txt',
      'D:\\项目\\file.txt', '\\\\server\\other\\项目\\file.txt', '\\\\server\\share\\项目二\\file.txt',
      'C:relative.txt', 'file.txt:stream', '.env:stream', 'src\\.git\\config', 'src\\.env.local', 'image.SVG']) {
      expect(capture(cwd, path), path).toBeUndefined()
    }
  }
})

it('keeps the POSIX backslash and outside-project exclusions', () => {
  vi.stubGlobal('process', Object.create(process, { platform: { value: 'darwin' } }))
  expect(capture('/project', 'src/file.txt')).toMatchObject({ path: 'src/file.txt' })
  expect(capture('/project', 'src\\file.txt')).toBeUndefined()
  expect(capture('/project', '/project-other/file.txt')).toBeUndefined()
})
