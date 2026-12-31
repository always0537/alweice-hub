import type { DOMWrapper } from '@vue/test-utils'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { Session, StillWorking, UpdateWait } from '../src/api'
import { page } from '../src/localUpdate'
import { ui } from '../src/ui'
import {
  answer,
  calls,
  error,
  later,
  openSection,
  router,
  sessionOf,
  settle,
  useFakeCore,
  wrapper,
} from './harness'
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
async function passRefresh() {
  await vi.advanceTimersByTimeAsync(1000)
  await flush()
}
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

type Part = Pick<DOMWrapper<Element>, 'get' | 'findAll'>

describe('while an update waits for conversations to stop', () => {
  const localWaiting = () => localRow().get('[data-test=update-waiting]')
  const titleOf = (el: Part) => el.get('[data-test=update-waiting-title]').text()
  const listOf = (el: Part) =>
    el
      .findAll('[data-test=update-waiting-session]')
      .map((b) => b.findAll('span').map((s) => s.text()))
  const button = (el: Part, test: string) => el.get(`[data-test=${test}]`)
  const posts = () =>
    calls
      .filter((c) => c.method === 'POST' && c.path.startsWith('/api/update/'))
      .filter((c) => c.path !== '/api/update/check')
      .map((c) => [c.path, JSON.parse(c.body!)])
  const machineReads = () => calls.filter((c) => c.method === 'GET' && c.path === '/api/machines')

  const three = [
    working('S1', { title: 'Fix login', needsYou: true }),
    working('S2', { title: 'Write docs', agent: 'Home' }),
    working('S3', { title: 'Build', turn: false, background: 2 }),
  ]

  async function openMachines(...args: Parameters<typeof openHub>) {
    await openHub(...args)
    await openSection('machines')
  }

  it('lists each conversation with its agent and why, and follows the list', async () => {
    fakeTimers()
    await openMachines([])
    await passRefresh()
    const reads = machineReads().length
    await says('local', waitFor(three))
    expect(titleOf(localWaiting())).toBe(
      'Waiting for 3 conversations to stop before updating to 0.9.0',
    )
    expect(listOf(localWaiting())).toEqual([
      ['Fix login', 'Work', 'Needs you'],
      ['Write docs', 'Home', 'Working'],
      ['Build', 'Work', '2 background tasks'],
    ])
    await says('local', waitFor([working('S3', { title: 'Build', turn: false, background: 1 })]))
    expect(titleOf(localWaiting())).toBe(
      'Waiting for 1 conversation to stop before updating to 0.9.0',
    )
    expect(listOf(localWaiting())).toEqual([['Build', 'Work', '1 background task']])
    await passRefresh()
    expect(machineReads()).toHaveLength(reads)
    expect(cover().exists()).toBe(false)

    await says('local', { status: 'canceled' })
    expect(localRow().find('[data-test=update-waiting]').exists()).toBe(false)
    expect(localRow().get('[data-test=machine-local-result]').text()).toBe('Update canceled')
    await passRefresh()
    expect(machineReads()).toHaveLength(reads + 1)
  })

  it('shows the same list and buttons to a window opened during the wait', async () => {
    await openMachines([machine('a', { update: waitFor(three) })])
    const waiting = machineRow('a').get('[data-test=update-waiting]')
    expect(listOf(waiting)).toHaveLength(3)
    expect(button(waiting, 'update-now').text()).toBe('Update now')
    expect(button(waiting, 'update-wait-cancel').text()).toBe('Cancel')
  })

  it('opens the conversation that is chosen, on its machine', async () => {
    const session = sessionOf('S1', { state: 'running', owner: OWNER })
    answer('GET /api/launches', ok({ owners: [OWNER] }))
    answer(
      `GET ${REMOTE}/sessions/S1/items`,
      ok({ session, seq: 1, items: [], pending: [], queued: [] }),
    )
    const update = waitFor([working('S1', { title: '' })])
    await openMachines([machine('a', { update })], {}, { a: [session] })
    const [chosen] = machineRow('a').findAll('[data-test=update-waiting-session]')
    expect(chosen!.get('[data-test=update-waiting-name]').text()).toBe('New conversation')
    await chosen!.trigger('click')
    await settle()
    expect(ui.dialog).toBe('none')
    expect(router.currentRoute.value.path).toBe('/m/a/sessions/S1')
  })

  it('Update now and Cancel tell the Hub which machine, and hold while they are sent', async () => {
    await openMachines([machine('a')])
    await says('a', waitFor(three))
    const waiting = machineRow('a').get('[data-test=update-waiting]')
    const now = button(waiting, 'update-now')
    const cancel = button(waiting, 'update-wait-cancel')
    const answered = later()
    answer('POST /api/update/now', answered.reply)
    await now.trigger('click')
    expect(posts()).toEqual([['/api/update/now', { machine: 'a' }]])
    expect(now.attributes('disabled')).toBeDefined()
    expect(cancel.attributes('disabled')).toBeDefined()
    answered.give({ status: 202, body: {} })
    await settle()
    expect(now.attributes('disabled')).toBeUndefined()

    answer('POST /api/update/cancel', { status: 202, body: {} })
    await cancel.trigger('click')
    await settle()
    expect(posts()[1]).toEqual(['/api/update/cancel', { machine: 'a' }])
  })

  it('a press that came too late shows how it is now, without an error', async () => {
    fakeTimers()
    await openMachines([])
    await passRefresh()
    await says('local', waitFor(three))
    answer('POST /api/update/cancel', error(409, 'NOT_WAITING', "This update isn't waiting."))
    answer('GET /api/machines', machineList([], localHub({ update: failedResult('no space') })))
    await button(localWaiting(), 'update-wait-cancel').trigger('click')
    await flush()
    expect(find('update-wait-error').exists()).toBe(false)
    await passRefresh()
    expect(find('update-waiting').exists()).toBe(false)
    expect(localRow().get('[data-test=machine-local-result]').text()).toContain('no space')
  })

  it('says beside the buttons why a press did not work', async () => {
    await openMachines([machine('a', { update: waitFor(three) })])
    const waiting = machineRow('a').get('[data-test=update-waiting]')
    answer(
      'POST /api/update/now',
      error(424, 'MACHINE_UNREACHABLE', "Can't reach this machine."),
      error(409, 'MACHINE_OFFLINE', 'offline'),
    )
    const shown: string[] = []
    for (let i = 0; i < 2; i++) {
      await button(waiting, 'update-now').trigger('click')
      await settle()
      const why = waiting.get('[data-test=update-wait-error]')
      expect(why.element.parentElement).toBe(button(waiting, 'update-now').element.parentElement)
      shown.push(why.text())
    }
    expect(shown).toEqual(["Can't reach this machine.", 'This machine is offline.'])
  })

  it('names the machine this computer waits for, and can only be canceled then', async () => {
    await openMachines([machine('gpu', { name: 'gpu' })])
    await says('local', waitFor([], { for: 'gpu' }))
    expect(titleOf(localWaiting())).toBe('Waiting for gpu to finish updating')
    expect(button(localWaiting(), 'update-now').attributes('disabled')).toBeDefined()
    expect(button(localWaiting(), 'update-wait-cancel').attributes('disabled')).toBeUndefined()
  })

  it('has no name for a machine that only the other Hub knows', async () => {
    await openMachines([machine('a', { update: waitFor([], { for: '01UNKNOWN' }) })])
    const waiting = machineRow('a').get('[data-test=update-waiting]')
    expect(titleOf(waiting)).toBe('Wait until the machines that are updating finish.')
  })

  it('keeps the buttons before the list, and the focus on them, as the list gets shorter', async () => {
    await openMachines([])
    await says('local', waitFor(three))
    const now = button(localWaiting(), 'update-now').element as HTMLElement
    now.focus()
    await says('local', waitFor([three[2]!]))
    expect(document.activeElement).toBe(now)
    expect(button(localWaiting(), 'update-now').element).toBe(now)
    const list = localWaiting().get('ul').element
    expect(now.compareDocumentPosition(list) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  })

  it('each of two that wait has its own buttons', async () => {
    await openMachines([machine('a', { update: waitFor(three) })], localHub({ update: waitFor(three) }))
    expect(wrapper.findAll('[data-test=update-now]')).toHaveLength(2)
    const answered = later()
    answer('POST /api/update/cancel', answered.reply)
    const remote = machineRow('a').get('[data-test=update-waiting]')
    await button(remote, 'update-wait-cancel').trigger('click')
    expect(posts()).toEqual([['/api/update/cancel', { machine: 'a' }]])
    expect(button(remote, 'update-now').attributes('disabled')).toBeDefined()
    expect(button(localWaiting(), 'update-now').attributes('disabled')).toBeUndefined()
    answered.give({ status: 202, body: {} })
    await says('a', { status: 'canceled' })
    expect(machineRow('a').find('[data-test=update-waiting]').exists()).toBe(false)
    expect(listOf(localWaiting())).toHaveLength(3)
  })
})
