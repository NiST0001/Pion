import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { describe, expect, it } from 'vitest'

const source = (path: string) => readFileSync(resolve(process.cwd(), path), 'utf8')

describe('explicit native JPEG preview composition source contract', () => {
  it('dispatches the reserved private worker before diagnostics and application startup', () => {
    const main = source('native/gpui/src/main.rs').split('fn main() {')[1]
    expect(main).toContain('std::env::args_os().skip(1)')
    expect(main).toContain('args.iter().any(|arg| arg == "--jpeg-preview-worker")')
    expect(main).toContain('args.len() == 1 && pion_native_dev::jpeg_preview_worker::run_stdio().is_ok()')
    expect(main.indexOf('std::process::exit(if success { 0 } else { 1 })')).toBeLessThan(main.indexOf('gpu_diagnostics::init()'))
    const composition = source('native/gpui/src/main.rs')
    expect(composition).toContain('if interactive {\n        let executable = std::env::current_exe()')
    expect(composition).toContain('preview_executable = Some(executable)')
  })

  it('keeps legacy root args and admits independent explicit interactive pairs', () => {
    const entry = source('src/host/agent-sidecar.ts')
    expect(entry).toContain("import { parseAgentSidecarOptions } from './agent-sidecar-options'")
    expect(entry).toContain('const paths = parseAgentSidecarOptions(process.argv.slice(2))')
    expect(entry).toContain('await serveAgentPipe(process.stdin, process.stdout, paths)')
    expect(entry.indexOf('const paths = parseAgentSidecarOptions(')).toBeLessThan(entry.indexOf('await serveAgentPipe('))
    const cli = source('src/host/agent-sidecar-options.ts')
    expect(cli).toContain('export function parseAgentSidecarOptions(')
    expect(cli).toContain('for (let index = 8; index < args.length; index++)')
    expect(cli).toContain("'--preview-executable'")
    expect(cli).toContain("'--external-opener'")
    expect(cli).toContain('readOnly && (previewExecutable !== undefined || externalOpener !== undefined)')
    const client = source('native/gpui/src/agent_client.rs')
    expect(client).toContain('mode==AgentMode::ReadOnly && (paths.preview_executable.is_some() || paths.external_opener.is_some())')
    expect(client).toContain('if let Some(path)=&paths.preview_executable {command.arg("--preview-executable").arg(path);}')
  })

  it('retains explicit path snapshots and holds the profile release behind the preview child lifetime', () => {
    const pipe = source('src/host/agent-pipe.ts')
    expect(pipe).toContain('Object.freeze({ ...paths, readOnly })')
    const service = source('src/host/agent-service.ts')
    expect(service).toContain('previewExecutable: paths.previewExecutable')
    expect(service.indexOf('absolute(paths.previewExecutable)')).toBeLessThan(service.indexOf('ProfileWriter.acquire'))
    expect(service).toContain("if (readOnly) throw new Error('Read-only preview executable forbidden')")
    expect(service).toContain('readOnly ? undefined : new NativeJpegPreviewWorker(owner, paths.previewExecutable)')
    expect(service).toContain('[0], undefined, jpegPreview)')
    expect(service.indexOf('attachmentPreview.shutdown()')).toBeGreaterThan(service.indexOf('await writer.release(async () =>'))
    const preview = source('src/host/native-attachment-preview.ts')
    expect(preview).toContain('this.jpegEncoder?.retire()')
    expect(preview).toContain('this.jpegEncoder.shutdown()')
  })
})
