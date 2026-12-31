import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import type { MachineView, Terminal } from '../src/api'
import TerminalPanel from '../src/components/terminal/TerminalPanel.vue'
import TerminalTab from '../src/components/terminal/TerminalTab.vue'
import { lockState } from '../src/lock'
import { session } from '../src/session'
import { startSessions } from '../src/sessions'
import { useTheme } from '../src/theme'
import { toastState } from '../src/toast'
import { FakeXterm } from './fake-xterm'
import {
  answer,
  aTerminal,
  calls,
  error,
  lastSocket,
  setTouchPrimary,
  state,
  terminalSockets,
  useFakeCore,
} from './harness'
import { fakeResizes } from './resize-helpers'

vi.mock('../src/terminal/xterm', async () => await import('./fake-xterm'))

useFakeCore()

const KIB = 1024
let resizes: ReturnType<typeof fakeResizes>
let page: VueWrapper<InstanceType<typeof TerminalPanel>>

beforeEach(() => {
  resizes = fakeResizes()
})
afterEach(() => {
  page?.unmount()
  vi.useRealTimers()
})

const xterm = () => FakeXterm.last!
const socket = () => terminalSockets.at(-1)!
const sentOf = (type: string) => socket().sent.filter((m) => m.type === type)
const inputs = () => sentOf('input')
const typed = (data: string, beat = 1) => ({ type: 'input', data, typed: true, beat })
const size = (cols: number, rows: number, claim: boolean) => ({ type: 'size', cols, rows, claim })

async function mounted(machine = 'local') {
  page = mount(TerminalPanel, { props: { machine, id: 'T1', viewOnly: false }, attachTo: document.body })
  await flushPromises()
}

function screen(mine = true, bytes = 10) {
  socket().serverSend({ type: 'screen', cols: 100, rows: 30, mine })
  socket().serverSendBytes(new Uint8Array(bytes))
  socket().serverSend({ type: 'screen-end' })
}

async function open({ mine = true, machine = 'local' } = {}) {
  await mounted(machine)
  socket().serverOpen()
  socket().serverSend({ type: 'beat', n: 1 })
  screen(mine)
  await nextTick()
  socket().sent.length = 0
  xterm().actionsAndByteCounts.length = 0
}

describe('connecting', () => {
  it('asks the machine of the terminal, and tells the size and the colors first', async () => {
    document.documentElement.style.setProperty('--text', '#111111')
    document.documentElement.style.setProperty('--code-bg', '#eeeeee')
    await mounted('a b')
    expect(new URL(socket().url).pathname).toBe('/api/machines/a%20b/api/terminals/T1/socket')
    socket().serverOpen()
    expect(socket().sent).toEqual([
      size(100, 30, false),
      { type: 'colors', fg: '#111111', bg: '#eeeeee' },
    ])

    document.documentElement.style.setProperty('--text', '#222222')
    useTheme().value = 'light'
    await nextTick()
    expect(sentOf('colors').at(-1)).toEqual({ type: 'colors', fg: '#222222', bg: '#eeeeee' })
    expect(xterm().colors).toMatchObject({ fg: '#222222' })
    useTheme().value = 'monokai'
    document.documentElement.removeAttribute('style')
  })

  it('takes no typing before the first beat', async () => {
    await mounted()
    socket().serverOpen()
    page.vm.send('a')
    expect(xterm().isReadOnly).toBe(true)
    expect(page.vm.connected).toBe(false)
    socket().serverSend({ type: 'beat', n: 1 })
    await nextTick()
    expect(xterm().isReadOnly).toBe(false)
    expect(page.vm.connected).toBe(true)
    page.vm.send('b')
    expect(inputs()).toEqual([typed('b')])
  })

  it('leaves nothing behind when the tab is left', async () => {
    await open()
    page.unmount()
    expect(socket().closedWith).not.toBeNull()
    expect(xterm().isDisposed).toBe(true)
  })
})

describe('a screen', () => {
  it('starts the terminal over once what came before is written, and then goes on', async () => {
    await open()
    xterm().isSlow = true
    socket().serverSendBytes(new Uint8Array(1))
    socket().serverSend({ type: 'screen', cols: 120, rows: 40, mine: true })
    socket().serverSendBytes(new Uint8Array(2))
    socket().serverSend({ type: 'screen-end' })
    socket().serverSendBytes(new Uint8Array(3))
    expect(xterm().actionsAndByteCounts).toEqual([1])
    xterm().catchUp()
    expect(xterm().actionsAndByteCounts).toEqual([1, 'start 120x40', 2, 'below 0', 3])
  })

  it('sends nothing of xterm.js itself while it is written, but what the user types', async () => {
    await open()
    xterm().isSlow = true
    socket().serverSend({ type: 'screen', cols: 100, rows: 30, mine: true })
    socket().serverSendBytes(new Uint8Array(2))
    socket().serverSend({ type: 'screen-end' })
    xterm().on.data('\x1b[I', false)
    xterm().on.data('\x1b[<35;4;5M', false)
    xterm().on.data('a', false)
    expect(inputs()).toEqual([typed('a')])
    xterm().catchUp()
    xterm().on.data('\x1b[I', false)
    expect(inputs().at(-1)).toMatchObject({ data: '\x1b[I', typed: false })
  })

  it('keeps one who scrolled up as far from the bottom as before', async () => {
    await open()
    xterm().below = 12
    screen()
    expect(xterm().actionsAndByteCounts.at(-1)).toBe('below 12')
  })

  it('is acknowledged as it is written, 64 KiB at a time', async () => {
    await open()
    socket().serverSend({ type: 'screen', cols: 100, rows: 30, mine: true })
    for (let i = 0; i < 4; i++) socket().serverSendBytes(new Uint8Array(50 * KIB))
    expect(sentOf('ack')).toEqual(Array(3).fill({ type: 'ack', bytes: 65536 }))
  })
})

describe('typing', () => {
  it('goes with the last beat; the focus and the mouse are not typing', async () => {
    await open()
    socket().serverSend({ type: 'beat', n: 7 })
    const reports = ['\x1b[I', '\x1b[O', '\x1b[<0;1;2m', '\x1b[M !!']
    for (const data of ['l', '\x1b[A', ...reports]) xterm().on.data(data, false)
    expect(inputs()).toEqual([
      typed('l', 7),
      typed('\x1b[A', 7),
      ...reports.map((data) => ({ type: 'input', data, typed: false, beat: 7 })),
    ])
  })

  it('that is long goes in pieces of at most 16 KiB, with every character whole', async () => {
    await open()
    const bytesOf = (text: unknown) => new TextEncoder().encode(String(text)).length
    const long = `a${'終'.repeat(6000)}${'😀'.repeat(5000)}`
    page.vm.send(long)
    const pieces = inputs().map((m) => m.data as string)
    expect(pieces.length).toBeGreaterThan(2)
    expect(pieces.join('')).toBe(long)
    expect(Math.max(...pieces.map(bytesOf))).toBeLessThanOrEqual(16 * KIB)

    socket().sent.length = 0
    page.vm.send('\x01'.repeat(20 * KIB))
    const messages = inputs().map((m) => JSON.stringify(m))
    expect(Math.max(...messages.map(bytesOf))).toBeLessThan(64 * KIB)
    expect(inputs().map((m) => m.data).join('')).toHaveLength(20 * KIB)
  })

  it('waits for a slow network, in order, each piece with the beat of its own time', async () => {
    await open()
    vi.useFakeTimers()
    page.vm.send('a'.repeat(16 * KIB))
    socket().bufferedAmount = 65 * KIB
    page.vm.send('b'.repeat(16 * KIB))
    page.vm.send('c')
    vi.advanceTimersByTime(3000)
    expect(inputs().map((m) => m.beat)).toEqual([1])
    socket().serverSend({ type: 'beat', n: 2 })
    socket().bufferedAmount = 0
    vi.advanceTimersByTime(100)
    expect(inputs().map((m) => [(m.data as string)[0], m.beat])).toEqual([
      ['a', 1],
      ['b', 2],
      ['c', 2],
    ])
  })

  it('keys are pressed the way the program asked for', async () => {
    await open()
    page.vm.press('Escape')
    page.vm.press('Tab')
    page.vm.press('ArrowUp')
    xterm().applicationCursorKeys = true
    page.vm.press('ArrowLeft')
    expect(inputs().map((m) => m.data)).toEqual(['\x1b', '\t', '\x1b[A', '\x1bOD'])
  })
})

describe('the size', () => {
  it('of another device stays until this one is clicked or typed in', async () => {
    await open({ mine: false })
    xterm().on.data('\x1b[I', false)
    await page.get('section').trigger('scroll')
    await page.get('section').trigger('wheel')
    xterm().on.data('\x1b[A', true)
    expect(sentOf('size')).toEqual([])

    await page.get('section').trigger('click')
    expect(sentOf('size')).toEqual([size(100, 30, true)])
    socket().sent.length = 0
    page.vm.send('a')
    expect(socket().sent).toEqual([size(100, 30, true), typed('a')])

    screen(true)
    socket().sent.length = 0
    page.vm.send('b')
    await page.get('section').trigger('click')
    expect(socket().sent).toEqual([typed('b')])
  })

  it('of another device can be scrolled sideways, and is drawn as it is', async () => {
    await open({ mine: false })
    const scrolls = () => page.get('.scroll-thin').classes('overflow-auto')
    expect(scrolls()).toBe(true)
    socket().serverSend({ type: 'screen', cols: 200, rows: 50, mine: false })
    expect(xterm().actionsAndByteCounts).toEqual(['start 200x50'])
    socket().serverSend({ type: 'screen-end' })
    screen(true)
    await nextTick()
    expect(scrolls()).toBe(false)
  })

  it('is told 100 ms after the last change, and not while the tab is not seen', async () => {
    await open()
    vi.useFakeTimers()
    for (const cols of [90, 80, 70]) {
      xterm().room = { cols, rows: 30 }
      resizes.resized()
      vi.advanceTimersByTime(90)
    }
    expect(sentOf('size')).toEqual([])
    vi.advanceTimersByTime(10)
    expect(sentOf('size')).toEqual([size(70, 30, false)])

    xterm().room = null
    resizes.resized()
    vi.advanceTimersByTime(1000)
    expect(sentOf('size')).toHaveLength(1)
  })
})

describe('copying', () => {
  const writeText = vi.fn(() => Promise.resolve())
  beforeEach(() => {
    writeText.mockReset().mockResolvedValue(undefined)
    vi.stubGlobal('navigator', Object.create(navigator, { clipboard: { value: { writeText } } }))
  })
  const copies = async (data: string) => {
    xterm().on.programCopies(data)
    await flushPromises()
  }

  it('what is selected takes the selection away, unless it fails', async () => {
    await open()
    await page.vm.copySelection()
    expect(writeText).not.toHaveBeenCalled()

    xterm().selected = 'some words'
    writeText.mockRejectedValueOnce(new Error('no'))
    xterm().on.copyKey()
    await flushPromises()
    expect(toastState.text).toBe("Couldn't copy")
    expect(xterm().selected).toBe('some words')

    xterm().on.copyKey()
    await flushPromises()
    expect(writeText).toHaveBeenLastCalledWith('some words')
    expect(xterm().selected).toBe('')
    expect(inputs()).toEqual([])
  })

  it('by a program is only writing, up to 128 KiB, and not again with a screen', async () => {
    await open()
    await copies(`c;${btoa(String.fromCharCode(...new TextEncoder().encode('中文 ok')))}`)
    expect(writeText.mock.calls).toEqual([['中文 ok']])

    writeText.mockClear()
    await copies('c;?')
    await copies(`c;${btoa('a'.repeat(128 * KIB + 1))}`)
    socket().serverSend({ type: 'screen', cols: 100, rows: 30, mine: true })
    await copies(`c;${btoa('old')}`)
    expect(writeText).not.toHaveBeenCalled()
    expect(inputs()).toEqual([])
  })
})

describe('pasting', () => {
  const question = () => document.querySelector('[data-test=paste-question]')
  const answer = async (name: 'paste-yes' | 'paste-cancel') => {
    document.querySelector<HTMLElement>(`[data-test=${name}]`)!.click()
    await flushPromises()
  }
  async function paste(text: string): Promise<Event> {
    const e = new Event('paste', { bubbles: true, cancelable: true })
    Object.assign(e, { clipboardData: { getData: () => text } })
    page.get('.size-full').element.dispatchEvent(e)
    await flushPromises()
    return e
  }
  const pasted = () => inputs().map((m) => m.data)

  it('shows the end of the output again to one who scrolled up', async () => {
    await open()
    xterm().below = 12
    await paste('ls')
    expect(xterm().below).toBe(0)
  })

  it('one line goes at once, by one way only', async () => {
    await open()
    const heard = vi.fn()
    page.get('.size-full .size-full').element.addEventListener('paste', heard)
    const e = await paste('ls -l')
    expect(e.defaultPrevented).toBe(true)
    expect(heard).not.toHaveBeenCalled()
    expect(inputs()).toEqual([typed('ls -l')])
  })

  it('more lines go whole where the shell takes them so, and cannot end early', async () => {
    await open()
    xterm().bracketedPaste = true
    await paste('a\r\nb\x1b[20\x1b[201~1~\nrm')
    expect(question()).toBeNull()
    expect(pasted()).toEqual(['\x1b[200~a\rb\rrm\x1b[201~'])

    socket().sent.length = 0
    await paste('a~\x9b201~b')
    expect(pasted()).toEqual(['\x1b[200~a~b\x1b[201~'])
  })

  it('more lines are asked about where each would run', async () => {
    await open()
    await paste('a\nb\nc')
    expect(question()!.textContent).toContain('Paste 3 lines?')
    expect(question()!.textContent).toContain('This shell runs each line as soon as it is pasted.')
    await answer('paste-cancel')
    expect(question()).toBeNull()
    expect(pasted()).toEqual([])

    await paste('a\n')
    expect(question()!.textContent).toContain('Paste 1 line?')
    await answer('paste-yes')
    expect(pasted()).toEqual(['a\r'])
  })
})

describe('the focus', () => {
  it('comes to the terminal, but not on a touch screen', async () => {
    await open()
    expect(xterm().isFocused).toBe(true)
    page.unmount()
    setTouchPrimary(true)
    await open()
    expect(xterm().isFocused).toBe(false)
  })
})

const SECOND = 1000
const fakeTimers = () => vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })

async function pass(ms: number) {
  vi.advanceTimersByTime(ms)
  await flushPromises()
}

describe('a connection that is lost', () => {
  beforeEach(() => answer('GET /api/auth/state', state(true, true)))

  it('is given up after 6 seconds without a sound, and nothing typed then is sent later', async () => {
    await open()
    fakeTimers()
    socket().serverSend({ type: 'beat', n: 2 })
    const old = socket()
    await pass(5.9 * SECOND)
    expect(old.closedWith).toBeNull()
    old.bufferedAmount = 65 * KIB
    page.vm.send('waiting')
    await pass(0.1 * SECOND)
    expect(old.closedWith).not.toBeNull()
    expect(page.vm.link).toBe('reconnecting')
    expect(xterm().isReadOnly).toBe(true)
    page.vm.send('lost')

    await pass(SECOND)
    expect(socket()).not.toBe(old)
    socket().serverOpen()
    socket().serverSend({ type: 'beat', n: 1 })
    await pass(SECOND)
    expect(page.vm.link).toBe('open')
    expect([...old.sent, ...socket().sent].filter((m) => m.type === 'input')).toEqual([])
  })

  it('has 12 seconds for the first message each time, and 6 from then on', async () => {
    await mounted()
    fakeTimers()
    for (const _ of ['first', 'again']) {
      page.vm.reconnect()
      const slow = socket()
      slow.serverOpen()
      await pass(11 * SECOND)
      expect(slow.closedWith).toBeNull()
      slow.serverSend({ type: 'beat', n: 1 })
      expect(page.vm.link).toBe('open')
      await pass(5.9 * SECOND)
      expect(slow.closedWith).toBeNull()
      await pass(0.1 * SECOND)
      expect(slow.closedWith).not.toBeNull()
      expect(page.vm.link).toBe('reconnecting')
    }
  })

  it('is not one whose beats wait behind much output', async () => {
    await open()
    fakeTimers()
    socket().serverSend({ type: 'beat', n: 3 })
    for (let i = 0; i < 5; i++) {
      await pass(5 * SECOND)
      socket().serverSendBytes(new Uint8Array(10))
    }
    page.vm.send('a')
    expect(inputs()).toEqual([typed('a', 3)])
  })

  it('is made again after 1, 2 and 4 seconds, then every 5, and at once after a beat', async () => {
    await open()
    fakeTimers()
    const waits: number[] = []
    for (let i = 0; i < 6; i++) {
      const before = terminalSockets.length
      socket().serverClose(1001)
      let waited = 0
      for (; terminalSockets.length === before && waited < 10; waited++) await pass(SECOND)
      waits.push(waited)
    }
    expect(waits).toEqual([1, 2, 4, 5, 5, 5])
    expect(calls.filter((c) => c.path === '/api/auth/state')).toEqual([])
    socket().serverOpen()
    socket().serverSend({ type: 'beat', n: 1 })
    socket().serverClose(1001)
    const before = terminalSockets.length
    await pass(SECOND)
    expect(terminalSockets).toHaveLength(before + 1)
  })

  it('does what its code says', async () => {
    session.signedIn = true
    await open()
    fakeTimers()
    let count = terminalSockets.length
    socket().serverClose(4410)
    expect(terminalSockets).toHaveLength(++count)
    expect(page.vm.link).toBe('connecting')

    socket().serverClose(4409)
    await pass(60 * SECOND)
    expect(page.vm.link).toBe('offline')
    expect(terminalSockets).toHaveLength(count)
    page.vm.reconnect()
    expect(terminalSockets).toHaveLength(++count)

    socket().serverClose(4404)
    await pass(0)
    expect(calls.filter((c) => c.path === '/api/terminals')).toHaveLength(1)
    await pass(SECOND)
    expect(terminalSockets).toHaveLength(++count)

    socket().serverClose(4423)
    expect(lockState.locked).toBe(true)
    await pass(60 * SECOND)
    expect(terminalSockets).toHaveLength(count)
  })

  it.each([
    ['4401', 4401],
    ['no code, when the core says so', 1006],
  ])('signs out with %s', async (_, code) => {
    session.phase = 'ready'
    session.signedIn = true
    await open()
    fakeTimers()
    answer('GET /api/auth/state', state(true, false))
    socket().serverClose(code)
    await pass(0)
    await pass(60 * SECOND)
    expect(session).toMatchObject({ signedIn: false, signedOutNotice: 'signedOut' })
    expect(terminalSockets).toHaveLength(1)
  })

  it('is not made again once the tab is left', async () => {
    await open()
    fakeTimers()
    socket().serverClose(1001)
    page.unmount()
    await pass(60 * SECOND)
    expect(terminalSockets).toHaveLength(1)
  })
})

describe('the notices', () => {
  let tab: VueWrapper
  afterEach(() => tab?.unmount())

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
  const event = (type: string, data: unknown, machine = 'local') =>
    lastSocket().serverSend({ machine, seq: 90, type, session: null, data })
  const notice = () => tab.find('[data-test=terminal-notice]')
  const textOf = () => (notice().exists() ? notice().get('[role=status]').text() : null)
  const press = async () => {
    await notice().get('[data-test=terminal-notice-action]').trigger('click')
    await flushPromises()
  }
  const errorOf = () => notice().get('[data-test=terminal-notice-error]').text()

  async function connect() {
    socket().serverOpen()
    socket().serverSend({ type: 'beat', n: 1 })
    screen()
    await flushPromises()
  }

  async function openTab(over: Partial<Terminal> = {}, machine = 'local') {
    session.phase = 'ready'
    session.signedIn = true
    const at = machine === 'local' ? '' : `/api/machines/${machine}`
    answer('GET /api/machines', ok({ machines: [box], configHosts: [] }))
    answer('GET /api/machines/a/api/sessions', ok({ sessions: [], seq: 0, run: 'A' }))
    answer('GET /api/machines/a/api/agents', ok({ agents: [] }))
    answer('GET /api/machines/a/api/quotas', ok({ seq: 0, quotas: [] }))
    answer('GET /api/launches', ok({ owners: ['mine'] }))
    answer(`GET ${at}/api/terminals`, ok({ terminals: [aTerminal('T1', over)] }))
    await startSessions()
    await flushPromises()
    tab = mount(TerminalTab, { props: { machine, id: 'T1' }, attachTo: document.body })
    await flushPromises()
    await connect()
  }

  function cannotType() {
    socket().sent.length = 0
    tab.getComponent(TerminalPanel).vm.send('a')
    expect(xterm().isReadOnly).toBe(true)
    expect(inputs()).toEqual([])
  }

  it('there is none while the terminal can be used', async () => {
    await openTab()
    expect(notice().exists()).toBe(false)
    expect(xterm().isReadOnly).toBe(false)
  })

  it('reconnecting, over the terminal', async () => {
    await openTab()
    socket().serverClose(1001)
    await nextTick()
    expect(textOf()).toBe('Reconnecting…')
    expect(notice().find('button').exists()).toBe(false)
    expect(notice().classes('absolute')).toBe(true)
    cannotType()
  })

  it('offline: says why it cannot reconnect, and goes on once the machine is back', async () => {
    await openTab({ owner: 'mine' }, 'a')
    socket().serverClose(4409)
    event('machine.state', { ...box, state: 'offline' })
    await nextTick()
    expect(textOf()).toBe('box is offline. Your command may still be running there.')
    cannotType()
    answer('POST /api/machines/a/connect', error(409, 'NO', 'No route.'))
    await press()
    expect(errorOf()).toBe('No route.')

    const count = terminalSockets.length
    event('machine.state', box)
    await nextTick()
    expect(terminalSockets).toHaveLength(count + 1)
    await connect()
    expect(notice().exists()).toBe(false)
  })

  it('offline, but the machine was never seen to go: Reconnect connects again', async () => {
    await openTab({ owner: 'mine' }, 'a')
    socket().serverClose(4409)
    await nextTick()
    answer('POST /api/machines/a/connect', { status: 202, body: {} })
    const count = terminalSockets.length
    await press()
    expect(terminalSockets).toHaveLength(count + 1)
  })

  it('ended: a new shell is typed in without loading the page again', async () => {
    await openTab()
    socket().serverSend({ type: 'ended', reason: 'exit' })
    event('terminal.updated', aTerminal('T1', { state: 'ended', endReason: 'exit' }))
    await nextTick()
    expect(textOf()).toBe('This shell has ended.')
    cannotType()
    answer('POST /api/terminals/T1/start', error(422, 'TERMINAL_START_FAILED', "Couldn't start."))
    await press()
    expect(errorOf()).toBe("Couldn't start.")

    answer('POST /api/terminals/T1/start', ok(aTerminal('T1')))
    await press()
    socket().serverClose(4410)
    await connect()
    expect(notice().exists()).toBe(false)
    tab.getComponent(TerminalPanel).vm.send('a')
    expect(inputs()).toEqual([typed('a')])
  })

  it('ended with the Hub', async () => {
    await openTab({ state: 'ended', endReason: 'hub-stopped' })
    expect(textOf()).toBe('This terminal ended when Alweice Hub restarted.')
    expect(notice().get('button').text()).toBe('Start a new shell')
  })

  it('another Hub: it is taken over, or says why not', async () => {
    await openTab({ owner: 'theirs' }, 'a')
    expect(textOf()).toBe('This terminal is used from another Hub.')
    cannotType()
    const takeOver = 'POST /api/machines/a/api/terminals/T1/take-over'
    answer(takeOver, error(503, 'MACHINE_BUSY', 'It is busy.'))
    await press()
    expect(errorOf()).toBe("Couldn't take over: It is busy.")

    answer(takeOver, ok(aTerminal('T1', { owner: 'mine' })))
    await press()
    socket().serverClose(4410)
    await connect()
    expect(notice().exists()).toBe(false)
    expect(xterm().isReadOnly).toBe(false)
  })

  it('another Hub, but it has ended by now: the list is read again and says so', async () => {
    await openTab({ owner: 'theirs' }, 'a')
    const takeOver = 'POST /api/machines/a/api/terminals/T1/take-over'
    answer(takeOver, error(409, 'TERMINAL_ENDED', 'This terminal has ended.'))
    const ended = aTerminal('T1', { state: 'ended', endReason: 'exit' })
    answer('GET /api/machines/a/api/terminals', ok({ terminals: [ended] }))
    await press()
    expect(textOf()).toBe('This shell has ended.')
  })
})
