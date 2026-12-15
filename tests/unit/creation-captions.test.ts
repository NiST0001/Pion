import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { captionFile, captionFilters } from '../../src/main/creation/captions'
import { renderSequence } from '../../src/main/creation/render'
import type { OpenProject, Sequence } from '../../src/shared/creation'

let root: string, seq: Sequence
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'oneiron 字幕-'))
  seq = { id: 's', name: '短片', tracks: [], width: 400, height: 100, fps: 30000, fpsDen: 1001, sampleRate: 48000, updatedAt: 0 }
})
afterEach(async () => { await rm(root, { recursive: true, force: true }) })

it('SRT 与 VTT 沿有理帧率按绝对边界换算，保留多行、特殊字符和不足一帧的字幕', async () => {
  const srt = join(root, '源.SRT'), vtt = join(root, '换算.vtt')
  await writeFile(srt, '\uFEFF1\r\n00:00:00,020 --> 00:00:01,001\r\n一 < 二 & 三\r\n第二行\r\n\r\n2\r\n00:00:01,001 --> 00:00:01,002\r\n尾帧')
  await captionFile(seq, 'captions.import', srt)
  const cues = [{ start: 1, duration: 29, text: '一 < 二 & 三\n第二行' }, { start: 30, duration: 1, text: '尾帧' }]
  expect(seq.captions).toMatchObject(cues)
  expect(new Set(seq.captions!.map(cue => cue.id)).size).toBe(2)
  await captionFile(seq, 'captions.export', vtt)
  expect(await readFile(vtt, 'utf8')).toBe('WEBVTT\n\n00:00:00.033 --> 00:00:01.001\n一 &lt; 二 &amp; 三\n第二行\n\n00:00:01.001 --> 00:00:01.034\n尾帧\n')
  await captionFile(seq, 'captions.import', vtt)
  expect(seq.captions).toMatchObject(cues)
})

it.each([24000, 30000, 60000])('%i/1001 逐帧往返 SRT 和 VTT，保留中文、空行与首尾空格', async fps => {
  seq.fps = fps
  const cues = [
    { start: 12, duration: 1, text: '  第一行\n\n“第二行”  ' },
    { start: 13, duration: 3, text: '甲 --> 乙 & <注>\n \t\n\u00A0\nA & B <i> 🪷' },
    { start: fps * 4 + 5, duration: 1, text: '跨小时  ' }
  ]
  seq.captions = cues.map((cue, i) => ({ ...cue, id: String(i), size: 24, color: '#F0ABCD' }))
  for (const ext of ['srt', 'vtt']) {
    const file = join(root, `多行.${ext}`)
    await captionFile(seq, 'captions.export', file)
    if (fps === 24000) expect(await readFile(file, 'utf8')).toContain(`00:00:00${ext === 'srt' ? ',' : '.'}501 -->`)
    await captionFile(seq, 'captions.import', file)
    expect(seq.captions).toMatchObject(cues)
  }
})

it('半帧按绝对时间向上取整，相邻字幕共用切点', async () => {
  seq.fps = 25; seq.fpsDen = 1
  const file = join(root, '对齐.srt')
  await writeFile(file, '1\n00:00:00,000 --> 00:00:00,580\n前\n\n2\n00:00:00,580 --> 00:00:01,000\n后\n')
  await captionFile(seq, 'captions.import', file)
  expect(seq.captions).toMatchObject([{ start: 0, duration: 15 }, { start: 15, duration: 10 }])
})

it('读取 VTT 标识、短时间码和定位参数；SRT 跨小时编号，整份导入成功才替换', async () => {
  seq.fps = 25; seq.fpsDen = 1
  const file = join(root, '段落.vtt'), out = join(root, '字幕.srt')
  await writeFile(file, 'WEBVTT 中文\n\nNOTE 第一幕\n说明\n\n镜头 a\n59:59.960 --> 01:00:01.000 align:start\n<i>你好</i>\n')
  await captionFile(seq, 'captions.import', file)
  expect(seq.captions).toMatchObject([{ start: 89999, duration: 26, text: '你好' }])
  await captionFile(seq, 'captions.export', out)
  expect(await readFile(out, 'utf8')).toBe('1\n00:59:59,960 --> 01:00:01,000\n你好\n')
  const original = seq.captions
  await writeFile(file, 'WEBVTT\n\n00:02.000 --> 00:03.000\n新\n\n00:04.000 --> 00:03.000\n倒序')
  await expect(captionFile(seq, 'captions.import', file)).rejects.toThrow('结束时间')
  expect(seq.captions).toBe(original)
})

it('VTT 双语正文移除语音、样式与时间标记；保留比较符、换行和转义后的字面内容', async () => {
  const file = join(root, '双语.vtt')
  await writeFile(file, 'WEBVTT\n\n00:00.100 --> 00:00.167\n<v 嘉宾><c.blue>甲 < 乙</c>\n<00:00.133>B > A&nbsp;&amp; &lt;i&gt; &amp;nbsp;</v>\n')
  await captionFile(seq, 'captions.import', file)
  expect(seq.captions).toMatchObject([{ start: 3, duration: 2, text: '甲 < 乙\nB > A\u00A0& <i> &nbsp;' }])
})

it('重叠字幕在静帧和成片中保持同一位置；拒绝将样式或时间当作滤镜', () => {
  const cue = { id: 'a', start: 0, duration: 2, text: '甲', size: 20 }
  seq.captions = [cue, { ...cue, id: 'b', start: 1, text: '乙' }]
  const full = captionFilters(seq)
  expect(captionFilters(seq, 1)).toEqual(full.map(filter => filter.split(':enable=')[0]))
  expect(captionFilters(seq, 2)).toEqual([full[1].split(':enable=')[0]])
  expect(captionFilters(seq, 3)).toEqual([])
  for (const patch of [{ color: '#000000,negate' }, { size: '20:fontcolor=red' }, { start: '0,2)' }]) {
    seq.captions = [{ ...cue, ...patch } as typeof cue]
    expect(() => captionFilters(seq)).toThrow('字幕')
  }
})

const ffmpeg = '/usr/bin/ffmpeg'
it.runIf(existsSync(ffmpeg))('双语字幕在 30000/1001 上编辑，截取、倍帧和缩放后保留原工程时钟与样式', async ({ onTestFinished }) => {
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  onTestFinished(() => { vi.unstubAllEnvs() })
  const file = join(root, '字幕.srt'), movie = join(root, '节选.mp4')
  await writeFile(file, '1\n00:00:00,100 --> 00:00:00,167\n你好\nHello\n')
  await captionFile(seq, 'captions.import', file)
  const cue = seq.captions![0]
  Object.assign(cue, { size: 22, color: '#FFCC55', text: `${cue.text}!` })
  seq.tracks = [{ id: 'a', kind: 'aiVideo', name: '黑场', start: 0, duration: 8, clips: [] }]
  const open: OpenProject = {
    entry: { id: 'p', name: 'p', file: join(root, 'p.oneironproj'), openedAt: 1 },
    project: { id: 'p', name: 'p', version: 1, revision: 1, updatedAt: 1, assets: [], types: [], entities: [], sequences: [seq], jobs: [] }
  }
  const saved = structuredClone(seq)
  await renderSequence(open, seq.id, movie, { start: 2, end: 6, width: 200, height: 100, fps: 60000, fpsDen: 1001 })
  const { stdout } = await promisify(execFile)(ffmpeg, ['-nostdin', '-v', 'error', '-i', movie, '-pix_fmt', 'gray', '-f', 'rawvideo', '-'], { encoding: 'buffer' })
  // The 400×100 picture occupies rows [25,75) in the padded 200×100 result. Inspect each decoded frame.
  const ink = (start: number, end: number) => Array.from({ length: 8 }, (_, i) =>
    stdout.subarray((100 * i + start) * 200, (100 * i + end) * 200).some(value => value > 100))
  expect(stdout.length).toBe(8 * 200 * 100)
  const visible = [false, false, true, true, true, true, false, false]
  expect(ink(25, 57)).toEqual(visible)
  expect(ink(62, 75)).toEqual(visible)
  expect(ink(75, 100)).not.toContain(true)
  expect(seq).toEqual(saved)
  cue.text = '改稿\nRevised'
  const out = join(root, '改稿.vtt')
  await captionFile(seq, 'captions.export', out)
  expect(await readFile(out, 'utf8')).toBe('WEBVTT\n\n00:00:00.100 --> 00:00:00.167\n改稿\nRevised\n')
})

it.runIf(existsSync(ffmpeg))('FFmpeg 烧录与同文 textfile 逐像素一致，含引号、反斜杠、百分号及图分隔符', async () => {
  const text = "中文 'a:b' \\ ; [v],%{pts}\n' :fontsize=9,negate; [out]"
  seq.captions = [{ id: 'a', start: 1, duration: 2, text, size: 16, color: '#FF0000' }]
  await writeFile(join(root, 'literal.txt'), text)
  const pixels = async (filter: string, count: number) => (await promisify(execFile)(ffmpeg, [
    '-nostdin', '-v', 'error', '-filter_complex', `color=black:s=400x100,format=rgb24,${filter}[out]`,
    '-map', '[out]', '-frames:v', String(count), '-f', 'rawvideo', '-'
  ], { cwd: root, encoding: 'buffer' })).stdout
  const full = await pixels(captionFilters(seq).join(','), 4)
  const preview = captionFilters(seq, 2).join(',')
  const reference = await pixels(preview.replace(/:text=[\s\S]*:fontsize=/, ':textfile=literal.txt:fontsize='), 1)
  expect(reference.some(value => value > 128)).toBe(true)
  expect(reference.every((value, i) => i % 3 === 0 || !value)).toBe(true)
  expect((await pixels(preview, 1)).equals(reference)).toBe(true)
  const black = Buffer.alloc(reference.length)
  expect(full.equals(Buffer.concat([black, reference, reference, black]))).toBe(true)
})
