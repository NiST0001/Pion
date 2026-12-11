import { describe, expect, it } from 'vitest'
import { nativeDisplayResponse, parseNativeDisplayDocument, projectRendererDisplay } from '../../../../src/shared/native-display-settings'
import { parseNativePluginInput } from '../../../../src/shared/desktop-protocol/native-p5-plugins'

function importedDisplay() {
  return projectRendererDisplay({ version: 1, origin: 'isolated-import', entries: [
    { version: 1, kind: 'display', key: 'pion:metrics:show-cost', value: 'true' },
    { version: 1, kind: 'display', key: 'pion:history-nav-gap', value: '7' }
  ] }).display
}

describe('final native settings shared schemas', () => {
  it('projects native overrides consistently while preserving immutable imports and private JSON', () => {
    const document = importedDisplay()
    document.future = { retained: [0, false] }
    document.nativePreferencesV1 = { showCost: false, showDuration: false, historyNavGap: 2,
      historyNavMaxVisible: 8, futurePreference: { retained: [0, false] } }
    const parsed = parseNativeDisplayDocument(JSON.stringify(document))
    expect(parsed).toEqual(document)
    expect(parsed.preferences).toEqual({ showCost: true, historyNavGap: 7 })
    expect(nativeDisplayResponse(parsed)).toEqual(nativeDisplayResponse(document))
    expect(nativeDisplayResponse(parsed).preferences).toEqual({ showCost: false, showDuration: false,
      historyNavGap: 2, historyNavMaxVisible: 8 })
    expect(parsed.nativePreferencesV1).toEqual(document.nativePreferencesV1)
  })

  it('keeps sparse overrides and validates known values at both shared boundaries', () => {
    const document = importedDisplay()
    document.nativePreferencesV1 = { future: 0 }
    expect(nativeDisplayResponse(parseNativeDisplayDocument(JSON.stringify(document))).preferences).toEqual(document.preferences)
    for (const invalid of [null, [], { showCost: 0 }, { showDuration: null }, { historyNavGap: 0 },
      { historyNavGap: 17 }, { historyNavMaxVisible: 0 }, { historyNavMaxVisible: 8.5 },
      { sessionPreviewDensity: 'invalid' }]) {
      document.nativePreferencesV1 = invalid
      expect(() => parseNativeDisplayDocument(JSON.stringify(document))).toThrow()
      expect(() => nativeDisplayResponse(document)).toThrow()
    }
    expect(nativeDisplayResponse().preferences).toEqual({})
  })

  it('accepts exact optional frozen installed-page IDs and retains strict keys', () => {
    const page = { offset: 0, limit: 8 }
    expect(parseNativePluginInput('installed', page)).toEqual(page)
    for (const snapshotId of [null, 'installed:1-frozen_page.2']) {
      expect(parseNativePluginInput('installed', { ...page, snapshotId })).toEqual({ ...page, snapshotId })
    }
    for (const snapshotId of [undefined, '', 'has spaces', '\n', '/', 0, false, {}, 'a'.repeat(129)]) {
      expect(() => parseNativePluginInput('installed', { ...page, snapshotId })).toThrow('invalid-input')
    }
    expect(() => parseNativePluginInput('installed', { ...page, snapshotId: null, refresh: true })).toThrow('invalid-input')
    expect(() => parseNativePluginInput('installed', { snapshotId: null, limit: 8 })).toThrow('invalid-input')
  })
})
