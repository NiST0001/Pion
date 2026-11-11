/** Private display-wrapper association only; never used for SDK appends or tool provenance. */
const sources = new WeakMap<object, object>()

export function getDisplaySource<T extends object>(message: T): T {
  return (sources.get(message) ?? message) as T
}

export function rememberDisplaySource(clone: object, source: object): void {
  const original = getDisplaySource(source)
  if (clone !== original) sources.set(clone, original)
}
