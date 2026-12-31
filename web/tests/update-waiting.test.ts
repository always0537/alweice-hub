import type { DOMWrapper } from '@vue/test-utils'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { Session, StillWorking, UpdateWait } from '../src/api'
import { page } from '../src/localUpdate'
import { lockState } from '../src/lock'
import { closeDialog, openNewConversation, ui } from '../src/ui'
import { closeRightPanel, openRightPanel } from '../src/workspace/layout'
import {
  answer,
  aTerminal,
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
  sayHello,
  send,
} from './update-helpers'

useFakeCore()

afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
  closeRightPanel()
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

const AGENT = {
  id: 'A1',
  name: 'Work',
  kind: 'claude',
  kindName: 'Claude Code',
  configDir: '/c',
  isDefault: true,
  status: 'ok',
  hint: null,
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
    const asked = calls.filter((c) => c.path === '/api/hub').length
    answer('GET /api/machines', machineList([], localHub({ update: failedResult('boom') })))
    await passPoll()
    expect(cover().exists()).toBe(false)
    expect(find('toast').text()).toContain('boom')
    expect(calls.filter((c) => c.path === '/api/hub')).toHaveLength(asked + 1)
    await says('local', INSTALLING)
    expect(cover().exists()).toBe(true)
  })

  const updated = localHub({ update: { status: 'done', from: '0.8.0', to: '0.9.0' } })

  it('loads the page again when it slept through the install', async () => {
    const reload = onReload()
    await openHub([], localHub({ update: waitFor([working('S1')]) }))
    answer('GET /api/hub', hub(2))
    answer('GET /api/machines', machineList([], updated))
    await send('resync', {})
    await settle()
    expect(reload).toHaveBeenCalledOnce()
  })

  it('loads the page again for a finished update when the core cannot be compared', async () => {
    const reload = onReload()
    await openHub([], localHub({ update: waitFor([working('S1')]) }))
    answer('GET /api/hub', 'network-error')
    await says('local', { status: 'done', from: '0.8.0', to: '0.9.0' })
    await settle()
    expect(reload).toHaveBeenCalledOnce()
  })

  it('loads the page again when it was locked during the install, and leaves the news to it', async () => {
    const reload = onReload()
    await openHub([], localHub({ update: waitFor([working('S1')]) }))
    lockState.locked = true
    await settle()
    answer('GET /api/hub', hub(2))
    answer('GET /api/machines', machineList([], updated))
    lockState.locked = false
    await settle()
    expect(reload).toHaveBeenCalledOnce()
    expect(find('toast').exists()).toBe(false)
  })

  it('says why the update of this computer failed before it was installed', async () => {
    const reload = onReload()
    await openHub([])
    await says('local', PREPARING)
    await says('local', failedResult('no network'))
    await settle()
    expect(find('toast').text()).toContain("Couldn't update this computer")
    expect(find('toast').text()).toContain('no network')
    expect(ui.dialog).toBe('none')
    expect(reload).not.toHaveBeenCalled()
  })

  it('stays as it is after a wait that ended on the same core', async () => {
    const reload = onReload()
    await openHub([])
    await says('local', waitFor([working('S1')]))
    const asked = () => calls.filter((c) => c.path === '/api/hub').length
    const before = asked()
    await says('local', { status: 'canceled' })
    await vi.waitFor(() => expect(asked()).toBe(before + 1))
    await settle()
    expect(reload).not.toHaveBeenCalled()
    expect(find('toast').exists()).toBe(false)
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

  describe('the terminals of that machine', () => {
    const TERMINALS = 'GET /api/machines/a/api/terminals'
    const waitingWith = async (sessions: StillWorking[], over: Partial<UpdateWait> = {}) => {
      const update = waitFor(sessions, over)
      await openMachines([machine('a', { features: ['terminals'], update })])
    }
    const busy = aTerminal('T1', { name: 'Dev server', busy: true })

    it('that run a command are named below, as ones the update ends', async () => {
      answer(TERMINALS, ok({ terminals: [busy, aTerminal('T2')] }))
      await waitingWith([working('S1')])
      const shown = find('update-waiting-terminals')
      expect(shown.get('p').text()).toBe('Terminals')
      expect(shown.findAll('li').map((li) => li.text())).toEqual(['Dev server'])
      expect(shown.text()).toContain("The update ends these terminals; it doesn't wait for them.")
    })

    it.each<[string, unknown, Partial<UpdateWait>]>([
      ['none runs a command', ok({ terminals: [aTerminal('T2')] }), {}],
      ['they cannot be read', error(500, 'INTERNAL', 'x'), {}],
      ['it waits for another machine', ok({ terminals: [busy] }), { for: 'b' }],
    ])('are not mentioned when %s', async (_name, reply, over) => {
      answer(TERMINALS, reply as ReturnType<typeof ok>)
      await waitingWith([working('S1')], over)
      expect(find('update-waiting').exists()).toBe(true)
      expect(find('update-waiting-terminals').exists()).toBe(false)
    })

    it('do not hold the update once the conversations have stopped', async () => {
      answer(TERMINALS, ok({ terminals: [busy] }))
      await waitingWith([working('S1')])
      await says('a', INSTALLING)
      expect(find('update-waiting').exists()).toBe(false)
      expect(machineRow('a').get('[data-test=machine-update-result]').text()).toBe('Updating…')
    })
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

describe('an update asked for outside the Machines page', () => {
  const OLD = { compatible: false, remoteApi: 0, remoteVersion: '0.3.0' }
  const NEW = { compatible: false, remoteApi: 2, remoteVersion: '1.0.0' }
  const seesMachines = () => ui.dialog === 'settings' && ui.section === 'machines'

  async function confirm(started: { local: boolean; machines: string[] }) {
    answer('POST /api/update', { status: 202, body: started })
    await wrapper.get('[data-test=update-confirm]').trigger('click')
    await settle()
  }
  async function updateFromSidebar(
    id: string,
    which = 'rail-machine-update',
    started = { local: false, machines: [id] },
  ) {
    await railRow(id).get(`[data-test=${which}]`).trigger('click')
    await confirm(started)
  }
  const scrolledTo = () => {
    const seen: string[] = []
    vi.spyOn(Element.prototype, 'scrollIntoView').mockImplementation(function (this: Element) {
      seen.push((this as HTMLElement).dataset.id ?? '')
    })
    return seen
  }

  it('from the sidebar: opens Machines at that machine once it waits', async () => {
    await openHub([machine('a', OLD), machine('b')])
    const seen = scrolledTo()
    await updateFromSidebar('a')
    await says('a', PREPARING)
    expect(ui.dialog).toBe('none')
    await says('a', waitFor([working('S1')]))
    await settle()
    expect(seesMachines()).toBe(true)
    expect(seen).toContain('a')
    expect(machineRow('a').findAll('[data-test=update-waiting-session]')).toHaveLength(1)
  })

  it('from the sidebar: at this computer when that one goes first', async () => {
    await openHub([machine('a', NEW)], localHub({ hasUpdate: true }))
    const seen = scrolledTo()
    await updateFromSidebar('a', 'rail-machine-update-local', { local: true, machines: [] })
    await says('local', waitFor([working('S1')]))
    await settle()
    expect(seesMachines()).toBe(true)
    expect(seen).toContain('local')
    expect(localRow().find('[data-test=update-waiting]').exists()).toBe(true)
  })

  it('from the file panel: opens Machines at that machine once it waits', async () => {
    const session = sessionOf('S1')
    answer(
      `GET ${REMOTE}/sessions/S1/items`,
      ok({ session, seq: 1, items: [], pending: [], queued: [] }),
    )
    await openHub([machine('a', OLD)], {}, { a: [session] }, '/m/a/sessions/S1')
    openRightPanel()
    await settle()
    const seen = scrolledTo()
    await wrapper.get('[data-test=panel-update]').trigger('click')
    await confirm({ local: false, machines: ['a'] })
    await says('a', waitFor([working('S1')]))
    await settle()
    expect(seesMachines()).toBe(true)
    expect(seen).toContain('a')
  })

  it.each([
    ['nothing to wait for', INSTALLING],
    ['a failed download', failedResult('no network')],
  ])('opens nothing with %s, nor for a later update it did not ask for', async (_name, next) => {
    await openHub([machine('a', OLD)])
    await updateFromSidebar('a')
    await says('a', PREPARING)
    await says('a', next)
    await says('a', { status: 'done', from: '0.8.0', to: '0.9.0' })
    await says('a', waitFor([working('S1')]))
    await settle()
    expect(ui.dialog).toBe('none')
  })

  it('forgets an update that ended before the answer to the press', async () => {
    await openHub([machine('a', OLD)])
    const answered = later()
    answer('POST /api/update', answered.reply)
    await railRow('a').get('[data-test=rail-machine-update]').trigger('click')
    await wrapper.get('[data-test=update-confirm]').trigger('click')
    await says('a', PREPARING)
    await says('a', failedResult('no network'))
    answered.give({ status: 202, body: { local: false, machines: ['a'] } })
    await settle()
    await says('a', waitFor([working('S1')]))
    await settle()
    expect(ui.dialog).toBe('none')
  })

  it('opens for the machine that waits after a failed update before it', async () => {
    await openHub([machine('a', { ...OLD, update: failedResult('no network') })])
    await updateFromSidebar('a')
    await says('a', waitFor([working('S1')]))
    await settle()
    expect(seesMachines()).toBe(true)
  })

  it('opens after the lock, when the wait began while the page was locked', async () => {
    await openHub([machine('a', OLD)])
    await updateFromSidebar('a')
    await says('a', PREPARING)
    lockState.locked = true
    await settle()
    const waits = machine('a', { ...OLD, update: waitFor([working('S1')]) })
    answer('GET /api/machines', machineList([waits]))
    lockState.locked = false
    await settle()
    expect(seesMachines()).toBe(true)
  })

  it('opens nothing after the lock for an update that ended meanwhile', async () => {
    await openHub([machine('a', OLD)])
    await updateFromSidebar('a')
    await says('a', PREPARING)
    lockState.locked = true
    await settle()
    answer('GET /api/machines', machineList([machine('a', OLD)]))
    lockState.locked = false
    await settle()
    await sayHello([machine('a', OLD)])
    await says('a', waitFor([working('S1')]))
    await settle()
    expect(railRow('a').find('[data-test=rail-machine-waiting]').exists()).toBe(true)
    expect(ui.dialog).toBe('none')
  })

  it('stays closed after an update asked for on the Machines page', async () => {
    await openHub([machine('a', OLD)])
    await openSection('machines')
    await machineRow('a').get('[data-test=machine-update]').trigger('click')
    await confirm({ local: false, machines: ['a'] })
    await wrapper.get('[role=dialog] header button').trigger('click')
    await says('a', waitFor([working('S1')]))
    await settle()
    expect(ui.dialog).toBe('none')
  })

  it('stays closed in a window that did not ask', async () => {
    await openHub([machine('a', OLD)])
    await says('a', PREPARING)
    await says('a', waitFor([working('S1')]))
    await settle()
    expect(ui.dialog).toBe('none')
    expect(railRow('a').get('[data-test=rail-machine-waiting]').text()).toBe('Waiting to update')
  })

  it('opens once for each update', async () => {
    await openHub([machine('a', OLD)])
    await updateFromSidebar('a')
    await says('a', waitFor([working('S1'), working('S2')]))
    await settle()
    expect(seesMachines()).toBe(true)
    closeDialog()
    await says('a', waitFor([working('S1')]))
    await settle()
    expect(ui.dialog).toBe('none')

    await says('a', { status: 'canceled' })
    await updateFromSidebar('a')
    await says('a', waitFor([working('S1')]))
    await settle()
    expect(seesMachines()).toBe(true)
  })

  async function openNewConversationForm() {
    const folder = '/w/typed'
    answer('GET /api/agents', ok({ agents: [AGENT] }))
    await openHub([machine('a', OLD)])
    await updateFromSidebar('a')
    openNewConversation({ cwd: '/w' })
    await settle()
    const field = wrapper.get('[data-test=new-conversation-form] input:not([type=radio])')
    await field.setValue(folder)
    return () => (field.element.isConnected ? (field.element as HTMLInputElement).value : null)
  }

  it('leaves an open dialog alone, and opens once that is closed', async () => {
    const typed = await openNewConversationForm()
    await says('a', waitFor([working('S1')]))
    await settle()
    expect(ui.dialog).toBe('newConversation')
    expect(typed()).toBe('/w/typed')
    closeDialog()
    await settle()
    expect(seesMachines()).toBe(true)
  })

  it('opens nothing when the wait ended before that dialog closed', async () => {
    const typed = await openNewConversationForm()
    await says('a', waitFor([working('S1')]))
    await says('a', INSTALLING)
    expect(typed()).toBe('/w/typed')
    closeDialog()
    await settle()
    expect(ui.dialog).toBe('none')
  })

  it('leaves a dialog that is not one of the main ones alone as well', async () => {
    await openHub([machine('a', OLD), machine('b', OLD)])
    await updateFromSidebar('a')
    await railRow('b').get('[data-test=rail-machine-update]').trigger('click')
    await says('a', waitFor([working('S1')]))
    await settle()
    expect(ui.dialog).toBe('none')
    await wrapper.get('[data-test=update-cancel]').trigger('click')
    await settle()
    expect(seesMachines()).toBe(true)
  })
})
