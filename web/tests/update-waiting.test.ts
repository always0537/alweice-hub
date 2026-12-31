import { afterEach, describe, expect, it, vi } from 'vitest'
import type { Session, StillWorking, UpdateWait } from '../src/api'
import { page } from '../src/localUpdate'
import { ui } from '../src/ui'
import { answer, calls, openSection, sessionOf, settle, useFakeCore, wrapper } from './harness'
import {
  failedResult,
  flush,
  localHub,
  machine,
  machineList,
  ok,
  openHub,
  send,
} from './update-helpers'

useFakeCore()

afterEach(() => {
  vi.useRealTimers()
})

const find = (test: string) => wrapper.find(`[data-test=${test}]`)
const cover = () => find('local-updating')
const machineRow = (id: string) => wrapper.get(`[data-test=machine][data-id="${id}"]`)
const localRow = () => wrapper.get('[data-test=machine-local-row]')
const railRow = (id: string) => wrapper.get(`[data-test=rail-machine-row][data-machine="${id}"]`)

const PREPARING = { status: 'running', phase: 'preparing' } as const
const INSTALLING = { status: 'running', phase: 'installing' } as const

const working = (id: string, over: Partial<StillWorking> = {}): StillWorking => ({
  id,
  title: `Title ${id}`,
  agent: 'Work',
  needsYou: false,
  turn: true,
  background: 0,
  ...over,
})
const waitFor = (sessions: StillWorking[], over: Partial<UpdateWait> = {}): UpdateWait => ({
  status: 'waiting',
  to: '0.9.0',
  for: null,
  sessions,
  ...over,
})
const says = (id: string, update: object) => send('machine.update', { id, ...update })

const fakeTimers = () => vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
const onReload = () => vi.spyOn(page, 'reload').mockImplementation(() => {})
const hub = (pid: number) => ok({ api: 1, version: '0.8.0', pid })
async function passPoll() {
  await vi.advanceTimersByTimeAsync(2000)
  await flush()
}

const REMOTE = '/api/machines/a/api'
const OWNER = 'browser-1'

async function openRemoteConversation() {
  const session: Session = sessionOf('S1', { state: 'running', owner: OWNER })
  answer('GET /api/launches', ok({ owners: [OWNER] }))
  answer(
    `GET ${REMOTE}/sessions/S1/items`,
    ok({ session, seq: 1, items: [{ type: 'user', text: 'hi' }], pending: [], queued: [] }),
  )
  await openHub([machine('a')], {}, { a: [session] }, '/m/a/sessions/S1')
}

describe('while the Hub prepares an update', () => {
  it('this computer: its row says so, and nothing is covered', async () => {
    await openHub([machine('a')])
    await openSection('machines')
    await says('local', PREPARING)
    expect(localRow().get('[data-test=machine-local-result]').text()).toBe('Updating…')
    expect(localRow().text()).not.toContain('Cancel')
    expect(cover().exists()).toBe(false)
    expect(ui.dialog).toBe('settings')
  })

  it('another machine: its row says so, and its conversations still work', async () => {
    await openRemoteConversation()
    await says('a', PREPARING)
    expect(find('chat-input').exists()).toBe(true)
    expect(find('machine-readonly').exists()).toBe(false)
    expect(railRow('a').get('[data-test=rail-machine-new]').attributes('disabled')).toBeUndefined()
    await openSection('machines')
    expect(machineRow('a').get('[data-test=machine-update-result]').text()).toBe('Updating…')
    expect(machineRow('a').text()).not.toContain('Cancel')
  })
})

describe('while the Hub installs an update', () => {
  it.each([
    ['installing', INSTALLING],
    ['from a Hub that names no phase', { status: 'running' }],
  ])('this computer: covers the whole page (%s)', async (_name, update) => {
    await openHub([])
    await openSection('machines')
    await says('local', update)
    expect(cover().exists()).toBe(true)
    expect(ui.dialog).toBe('none')
  })

  it.each([
    ['installing', INSTALLING],
    ['from a Hub that names no phase', { status: 'running' }],
  ])('another machine: greys it out (%s)', async (_name, update) => {
    await openRemoteConversation()
    await says('a', update)
    expect(cover().exists()).toBe(false)
    expect(find('chat-input').exists()).toBe(false)
    expect(find('machine-readonly').text()).toBe('This machine is updating.')
    expect(railRow('a').get('[data-test=rail-machine-state]').text()).toBe('Updating…')
    expect(railRow('a').get('[data-test=rail-machine-new]').attributes('disabled')).toBeDefined()
  })

  it('loads the page again for the core that came after the one it waited on', async () => {
    const reload = onReload()
    await openHub([])
    fakeTimers()
    answer('GET /api/hub', hub(1))
    await says('local', waitFor([working('S1')]))
    answer('GET /api/hub', hub(1), hub(2))
    answer('GET /api/machines', machineList([], localHub({ update: INSTALLING })))
    await says('local', INSTALLING)
    expect(cover().exists()).toBe(true)
    await passPoll()
    expect(reload).not.toHaveBeenCalled()
    await passPoll()
    expect(reload).toHaveBeenCalledOnce()
  })

  it('knows the core it waited on when the new one is the first to answer', async () => {
    const reload = onReload()
    await openHub([])
    fakeTimers()
    answer('GET /api/hub', hub(1))
    await says('local', waitFor([working('S1')]))
    answer('GET /api/hub', hub(2))
    await says('local', INSTALLING)
    await passPoll()
    expect(reload).toHaveBeenCalledOnce()
  })

  it('asks for the core again when it did not answer before', async () => {
    const reload = onReload()
    await openHub([])
    fakeTimers()
    answer('GET /api/hub', 'network-error')
    await says('local', PREPARING)
    answer('GET /api/hub', hub(1), hub(2))
    await says('local', INSTALLING)
    expect(reload).not.toHaveBeenCalled()
    await passPoll()
    expect(reload).toHaveBeenCalledOnce()
  })

  it('covers a window opened during the wait, which asked for nothing', async () => {
    const reload = onReload()
    await openHub([], localHub({ update: waitFor([working('S1')]) }))
    expect(cover().exists()).toBe(false)
    fakeTimers()
    answer('GET /api/hub', hub(2))
    await says('local', INSTALLING)
    expect(cover().exists()).toBe(true)
    await passPoll()
    expect(reload).toHaveBeenCalledOnce()
    expect(calls.filter((c) => c.method === 'POST' && c.path === '/api/update')).toEqual([])
  })

  it('uncovers when the same core says it failed, and covers again next time', async () => {
    await openHub([])
    fakeTimers()
    await says('local', INSTALLING)
    answer('GET /api/machines', machineList([], localHub({ update: failedResult('boom') })))
    await passPoll()
    expect(cover().exists()).toBe(false)
    expect(find('toast').text()).toContain('boom')
    await says('local', INSTALLING)
    expect(cover().exists()).toBe(true)
  })

  it('says once that this computer was updated, also when loaded before the end', async () => {
    fakeTimers()
    await openHub([], localHub({ update: INSTALLING }))
    expect(cover().exists()).toBe(true)
    const done = localHub({ update: { status: 'done', from: '0.8.0', to: '0.9.0' } })
    answer('GET /api/machines', machineList([], done))
    await passPoll()
    expect(cover().exists()).toBe(false)
    expect(find('toast').text()).toBe('This computer was updated to 0.9.0')
    wrapper.unmount()
    await vi.advanceTimersByTimeAsync(5000)
    await openHub([], done)
    await settle()
    expect(find('toast').exists()).toBe(false)
  })
})
