import { GENERATED_PNG_VALIDATION_LIMITS } from './png-validation'

/** Copy via native slots, bypassing custom getters/iterators and Buffer.slice
 * views. Callers own validation and use this independent copy across awaits. */
export function snapshotGeneratedPngBytes(value: Uint8Array): Uint8Array {
  if (!ArrayBuffer.isView(value) || !(value instanceof Uint8Array)) throw new Error('Invalid generated PNG bytes')
  const prototype = Object.getPrototypeOf(Uint8Array.prototype)
  const view = new Uint8Array(Reflect.get(prototype, 'buffer', value),
    Reflect.get(prototype, 'byteOffset', value), Reflect.get(prototype, 'byteLength', value))
  if (view.byteLength < 57 || view.byteLength > GENERATED_PNG_VALIDATION_LIMITS.maxBytes) throw new Error('Invalid generated PNG byte size')
  return new Uint8Array(view)
}
