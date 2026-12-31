import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import TerminalPanel from '../src/components/terminal/TerminalPanel.vue'
import { useTheme } from '../src/theme'
import { FakeXterm } from './fake-xterm'
import { setTouchPrimary, terminalSockets, useFakeCore } from './harness'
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
  page = mount(TerminalPanel, { props: { machine, id: 'T1' }, attachTo: document.body })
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
  xterm().done.length = 0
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
    expect(xterm().done).toEqual([1])
    xterm().catchUp()
    expect(xterm().done).toEqual([1, 'start 120x40', 2, 'below 0', 3])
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
    expect(xterm().done.at(-1)).toBe('below 12')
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
    await page.trigger('scroll')
    await page.trigger('wheel')
    xterm().on.data('\x1b[A', true)
    expect(sentOf('size')).toEqual([])

    await page.trigger('click')
    expect(sentOf('size')).toEqual([size(100, 30, true)])
    socket().sent.length = 0
    page.vm.send('a')
    expect(socket().sent).toEqual([size(100, 30, true), typed('a')])

    screen(true)
    socket().sent.length = 0
    page.vm.send('b')
    await page.trigger('click')
    expect(socket().sent).toEqual([typed('b')])
  })

  it('of another device can be scrolled sideways, and is drawn as it is', async () => {
    await open({ mine: false })
    const scrolls = () => page.get('.scroll-thin').classes('overflow-auto')
    expect(scrolls()).toBe(true)
    socket().serverSend({ type: 'screen', cols: 200, rows: 50, mine: false })
    expect(xterm().done).toEqual(['start 200x50'])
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
