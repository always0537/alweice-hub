import { flushPromises, type DOMWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView, Terminal } from '../src/api'
import { loadDraft, saveDraft } from '../src/draft'
import { lockState } from '../src/lock'
import { FakeXterm } from './fake-xterm'
import {
  answer,
  aTerminal,
  lastSocket,
  open,
  router,
  setScreenWidth,
  setTouchPrimary,
  settle,
  signOut,
  state,
  terminalSockets,
  useFakeCore,
  wrapper,
} from './harness'

vi.mock('../src/terminal/xterm', async () => await import('./fake-xterm'))

useFakeCore()

const windowWidth = window.innerWidth
const setWidth = (value: number) => {
  setScreenWidth(value)
  Object.defineProperty(window, 'innerWidth', { value, configurable: true })
}

beforeEach(() => {
  setTouchPrimary(true)
  setWidth(390)
})
afterEach(() => {
  setWidth(windowWidth)
  vi.useRealTimers()
})

const box: MachineView = {
  id: 'a',
  name: 'box',
  target: 'wc@a',
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.21.0',
  remoteApi: 1,
  features: ['terminals'],
}

const ok = (body: unknown) => ({ status: 200, body })
const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
const xterm = () => FakeXterm.last!
const socket = () => terminalSockets.at(-1)!
const inputs = () => socket().sent.filter((m) => m.type === 'input').map((m) => m.data)
const event = (type: string, data: unknown, machine = 'local') =>
  lastSocket().serverSend({ machine, seq: 90, type, session: null, data })

async function connect() {
  await vi.dynamicImportSettled()
  await settle()
  socket().serverOpen()
  socket().serverSend({ type: 'beat', n: 1 })
  socket().serverSend({ type: 'screen', cols: 100, rows: 30, mine: true })
  socket().serverSend({ type: 'screen-end' })
  await settle()
  socket().sent.length = 0
}

async function openTerminal(terminals: Terminal[] = [aTerminal('T1'), aTerminal('T2')]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/terminals', ok({ terminals }))
  await open('/terminals/T1')
  await connect()
}

async function openRemote(over: Partial<Terminal> = {}) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/machines', ok({ machines: [box], configHosts: [] }))
  answer('GET /api/machines/a/api/sessions', ok({ sessions: [], seq: 0, run: 'A' }))
  answer('GET /api/machines/a/api/agents', ok({ agents: [] }))
  answer('GET /api/machines/a/api/quotas', ok({ seq: 0, quotas: [] }))
  answer('GET /api/launches', ok({ owners: ['mine'] }))
  answer('GET /api/machines/a/api/terminals', ok({ terminals: [aTerminal('T1', { owner: 'mine', ...over })] }))
  await open('/m/a/terminals/T1')
  await connect()
}

async function go(path: string) {
  await router.push(path)
  await connect()
}

const field = () => byTest('terminal-field') as DOMWrapper<HTMLTextAreaElement>
const typedText = () => field().element.value

async function send() {
  await byTest('terminal-send').trigger('click')
}

function compose(type: 'start' | 'update' | 'end', data: string) {
  field().element.dispatchEvent(new CompositionEvent(`composition${type}`, { data, bubbles: true }))
}

describe('the text field', () => {
  it('goes to the shell as typed lines, each with an Enter, and is empty then', async () => {
    await openTerminal()
    await field().setValue('ls -l')
    await send()
    expect(inputs()).toEqual(['ls -l\r'])
    expect(typedText()).toBe('')
    await send()
    expect(inputs()).toEqual(['ls -l\r', '\r'])

    await field().setValue('cd /tmp\nls')
    await send()
    expect(inputs().at(-1)).toBe('cd /tmp\rls\r')
    expect(document.querySelector('[data-test=paste-question]')).toBeNull()
  })

  it("leaves the keyboard's Enter to the field, as a new line", async () => {
    await openTerminal()
    await field().setValue('ls')
    const enter = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })
    field().element.dispatchEvent(enter)
    expect(enter.defaultPrevented).toBe(false)
    expect(inputs()).toEqual([])
  })

  it('is not sent in the middle of a character: Send waits for its end', async () => {
    await openTerminal()
    compose('start', '')
    compose('update', 'ㄋㄧ')
    await field().setValue('echo ㄋㄧ')
    await send()
    expect(inputs()).toEqual([])
    await field().setValue('echo 你')
    compose('end', '你')
    expect(inputs()).toEqual(['echo 你\r'])

    compose('start', '')
    compose('update', 'ㄋ')
    await send()
    await field().setValue('')
    compose('end', '')
    expect(inputs()).toHaveLength(1)
  })

  it("sends at once a Latin word that Android's keyboard still composes", async () => {
    await openTerminal()
    field().element.focus()
    field().element.addEventListener('blur', () => compose('end', 'ls'))
    compose('start', '')
    compose('update', 'ls')
    await field().setValue('ls')
    await send()
    expect(inputs()).toEqual(['ls\r'])
    expect(document.activeElement).toBe(field().element)
  })

  it('keeps the taps on the terminal from its own input field', async () => {
    await openTerminal()
    xterm().focus()
    expect(xterm().isFocused).toBe(false)
  })

  it('is not there on a computer', async () => {
    setTouchPrimary(false)
    await openTerminal()
    expect(byTest('terminal-panel').exists()).toBe(true)
    expect(byTest('phone-controls').exists()).toBe(false)
    xterm().focus()
    expect(xterm().isFocused).toBe(true)
  })
})

describe('what is typed and not sent', () => {
  it('stays with its terminal: another tab, a new page, the lock', async () => {
    await openTerminal()
    await field().setValue('one')
    await go('/terminals/T2')
    expect(typedText()).toBe('')
    await field().setValue('two')
    await go('/terminals/T1')
    expect(typedText()).toBe('one')

    await field().setValue('one more')
    window.dispatchEvent(new Event('pagehide'))
    expect(loadDraft('terminal:local/T1')).toBe('one more')

    await field().setValue('one more word')
    lockState.locked = true
    await settle()
    expect(field().exists()).toBe(false)
    lockState.locked = false
    await settle()
    await connect()
    expect(typedText()).toBe('one more word')

    await send()
    expect(loadDraft('terminal:local/T1')).toBeNull()
    expect(loadDraft('terminal:local/T2')).toBe('two')
  })

  it('goes when the terminal goes, also one that went while nobody looked', async () => {
    saveDraft('terminal:local/T9', 'of one that is gone')
    saveDraft('local/S1', 'of a conversation')
    await openTerminal()
    expect(loadDraft('terminal:local/T9')).toBeNull()
    await field().setValue('one')
    event('terminal.removed', { id: 'T1' })
    await settle()
    expect(field().exists()).toBe(false)
    expect(loadDraft('terminal:local/T1')).toBeNull()
    expect(loadDraft('local/S1')).toBe('of a conversation')
  })

  it.each(['offline', 'incompatible'])('stays while its machine is %s', async (why) => {
    saveDraft('terminal:a/T9', 'kept')
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/machines', ok({ machines: [box], configHosts: [] }))
    answer('GET /api/machines/a/api/sessions', ok({ sessions: [], seq: 0, run: 'A' }))
    answer('GET /api/machines/a/api/agents', ok({ agents: [] }))
    answer('GET /api/machines/a/api/quotas', ok({ seq: 0, quotas: [] }))
    answer('GET /api/machines/a/api/terminals', ok({ terminals: [], [why]: true }))
    await open('/')
    expect(loadDraft('terminal:a/T9')).toBe('kept')
  })

  it('goes at sign-out', async () => {
    await openTerminal()
    await field().setValue('one')
    answer('POST /api/auth/logout', { status: 204 })
    await signOut()
    expect(loadDraft('terminal:local/T1')).toBeNull()
  })
})

describe('a terminal that cannot be typed in', () => {
  const isUsable = () => byTest('terminal-send').attributes('disabled') === undefined

  async function keepsWhatIsTyped() {
    await settle()
    expect(isUsable()).toBe(false)
    await send()
    expect(inputs()).toEqual([])
    expect(typedText()).toBe('ls')
  }

  it.each([
    ['reconnecting', () => socket().serverClose(1001)],
    ['offline', () => socket().serverClose(4409)],
    ['ended', () => socket().serverSend({ type: 'ended', reason: 'exit' })],
  ])('%s: nothing is sent, and what is typed stays', async (_, stop) => {
    await openRemote()
    await field().setValue('ls')
    expect(isUsable()).toBe(true)
    stop()
    await keepsWhatIsTyped()
  })

  it('of another Hub: the same', async () => {
    await openRemote({ owner: 'theirs' })
    await field().setValue('ls')
    await keepsWhatIsTyped()
  })
})

it('the keyboard of the phone pushes the controls up by what it covers', async () => {
  const viewport = Object.assign(new EventTarget(), { offsetTop: 0, height: 800, scale: 1 })
  vi.stubGlobal('visualViewport', viewport)
  await openTerminal()
  const tab = byTest('terminal-tab').element as HTMLElement
  tab.getBoundingClientRect = () => new DOMRect(0, 44, 390, 756)
  viewport.height = 500
  viewport.dispatchEvent(new Event('resize'))
  await flushPromises()
  expect(tab.style.paddingBottom).toBe('300px')
  viewport.height = 800
  viewport.dispatchEvent(new Event('resize'))
  await flushPromises()
  expect(tab.style.paddingBottom).toBe('0px')
})
