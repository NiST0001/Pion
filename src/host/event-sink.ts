/** A host-owned event destination. Binding and retirement remain with the service owner. */
export interface HostEventSink {
  isAlive(): boolean
  send(channel: string, payload: unknown): void
}
