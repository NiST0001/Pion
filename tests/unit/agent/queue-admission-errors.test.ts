import { describe, expect, it } from 'vitest'
import { projectQueueAdmissionErrors } from '../../../src/shared/types'

const error = { runId: 'second', code: 'admission-failed' as const }
describe('bounded queue admission errors', () => {
  it('projects fixed fields only, rejecting wrong IDs, unknown codes and ambiguous identities', () => {
    expect(projectQueueAdmissionErrors([{ ...error, message: '<script>secret</script>', credential: 'Bearer secret' }], ['first', 'second']))
      .toEqual([error])
    expect(projectQueueAdmissionErrors([{ ...error, code: 'Bearer secret' }], ['second'])).toEqual([])
    expect(projectQueueAdmissionErrors([error], ['first'])).toEqual([])
    expect(projectQueueAdmissionErrors([error], ['second', 'second'])).toEqual([])
    expect(projectQueueAdmissionErrors([error], [null])).toEqual([])
    expect(projectQueueAdmissionErrors(undefined, ['second'])).toEqual([])
  })
})
