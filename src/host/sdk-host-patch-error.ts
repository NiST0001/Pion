/** Known local startup rejection before creating any SDK child process. */
export class SdkHostPatchError extends Error {
  constructor() {
    super('SDK RpcClient lacks Pion host capability version 1')
    this.name = 'SdkHostPatchError'
  }
}
