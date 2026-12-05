import { expect, it, vi } from 'vitest'
import { ComputerUseService } from '../../../src/main/computer-use/service'
import { WaylandComputerUseDriver } from '../../../src/main/computer-use/wayland-driver'
import { createDisabledComputerUseStatus } from '../../../src/shared/computer-use'

it('constructing the service/driver and reading inactive status never spawns or probes', () => {
  const spawn = vi.fn(() => { throw new Error('unexpected helper execution') })
  const factory = vi.fn(() => new WaylandComputerUseDriver('/explicit/project/helper', false, spawn))
  const publish = vi.fn(), clock = vi.fn(() => 1), randomId = vi.fn(() => 'id-1')
  new WaylandComputerUseDriver('/explicit/project/helper', false, spawn)
  const coordination = { claim: vi.fn(async () => { throw new Error('unexpected coordination claim') }), release: vi.fn(async () => { throw new Error('unexpected coordination release') }) }
  const service = new ComputerUseService({ coordination, driverFactory: factory, publish, clock, randomId })
  expect(service.getState()).toEqual(createDisabledComputerUseStatus())
  service.getState().budget.captures = 80
  expect(service.getState().budget.captures).toBe(0)
  for (const callback of [spawn, factory, publish, clock, randomId, coordination.claim, coordination.release]) expect(callback).not.toHaveBeenCalled()
})
