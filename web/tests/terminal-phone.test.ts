import { flushPromises, type DOMWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView, Terminal } from '../src/api'
import { loadDraft, saveDraft } from '../src/draft'
import { lockState } from '../src/lock'
import { toastState } from '../src/toast'
import { FakeXterm } from './fake-xterm'
import {
  answer,
  aTerminal,
  calls,
  error,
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
  window.dispatchEvent(new Event('resize'))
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

function compose(type: 'start' | 'update' | 'end', data: string, el = field().element) {
  el.dispatchEvent(new CompositionEvent(`composition${type}`, { data, bubbles: true }))
}

function endsWhenLeft(el: HTMLTextAreaElement, data: string) {
  el.blur = () => {
    compose('end', data, el)
    HTMLElement.prototype.blur.call(el)
  }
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

  it.each(['ls', 'für', 'файл'])("sends at once %s, which Android's keyboard still composes", async (word) => {
    await openTerminal()
    field().element.focus()
    endsWhenLeft(field().element, word)
    compose('start', '')
    compose('update', word)
    await field().setValue(word)
    await send()
    expect(inputs()).toEqual([`${word}\r`])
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

const tap = async (name: string) => {
  const button = byTest(name)
  const press = new Event('pointerdown', { bubbles: true, cancelable: true })
  button.element.dispatchEvent(press)
  await button.trigger('click')
  await flushPromises()
  return press.defaultPrevented
}
const isPressed = (name: string) => byTest(name).attributes('aria-pressed') === 'true'

function typeInto(el: HTMLTextAreaElement, data: string): void {
  const options = { data, inputType: 'insertText', bubbles: true, cancelable: true }
  if (!el.dispatchEvent(new InputEvent('beforeinput', options))) return
  el.value += data
  el.dispatchEvent(new InputEvent('input', options))
}

describe('the keys a phone lacks', () => {
  it('send what they are, and leave the text field and its focus alone', async () => {
    await openTerminal()
    await field().setValue('half')
    field().element.focus()
    const sentBy = {
      'key-Escape': '\x1b',
      'key-Tab': '\t',
      'key-ctrl-c': '\x03',
      'key-ArrowLeft': '\x1b[D',
      'key-ArrowUp': '\x1b[A',
      'key-ArrowDown': '\x1b[B',
      'key-ArrowRight': '\x1b[C',
    }
    for (const name of Object.keys(sentBy)) expect(await tap(name)).toBe(true)
    expect(inputs()).toEqual(Object.values(sentBy))
    expect(typedText()).toBe('half')
    expect(document.activeElement).toBe(field().element)
  })

  it('cannot be used while the terminal cannot be typed in, and Ctrl is let go', async () => {
    await openTerminal()
    await tap('key-ctrl')
    socket().serverClose(1001)
    await settle()
    const buttons = wrapper.findAll('[data-test=phone-controls] button')
    expect(buttons).toHaveLength(11)
    expect(buttons.filter((b) => b.attributes('disabled') === undefined)).toEqual([])
    expect(isPressed('key-ctrl')).toBe(false)
    typeInto(field().element, 'c')
    expect(typedText()).toBe('c')
  })

  it.each([
    ['c', '\x03'],
    ['C', '\x03'],
    ['[', '\x1b'],
    ['\\', '\x1c'],
    ['@', '\x00'],
    ['?', '\x7f'],
  ])('Ctrl and then %s sends a control character instead of it, once', async (key, control) => {
    await openTerminal()
    await tap('key-ctrl')
    expect(isPressed('key-ctrl')).toBe(true)
    typeInto(field().element, key)
    await flushPromises()
    expect(inputs()).toEqual([control])
    expect(typedText()).toBe('')
    expect(isPressed('key-ctrl')).toBe(false)
    typeInto(field().element, key)
    expect(typedText()).toBe(key)
    expect(inputs()).toHaveLength(1)
  })

  it('Ctrl again lets it go, and so does a character that has no control character', async () => {
    await openTerminal()
    await tap('key-ctrl')
    await tap('key-ctrl')
    typeInto(field().element, 'c')
    await tap('key-ctrl')
    typeInto(field().element, '你')
    await flushPromises()
    expect(isPressed('key-ctrl')).toBe(false)
    expect(typedText()).toBe('c你')
    expect(inputs()).toEqual([])
  })

  it("Ctrl works with Android's keyboard, which composes and cannot be stopped", async () => {
    await openTerminal()
    const el = field().element
    await field().setValue('ec')
    await tap('key-ctrl')
    compose('start', 'ec')
    compose('update', 'ech')
    const data = { data: 'ech', inputType: 'insertCompositionText', bubbles: true }
    el.dispatchEvent(new InputEvent('beforeinput', data))
    el.value = 'ech'
    el.dispatchEvent(new InputEvent('input', data))
    await flushPromises()
    expect(inputs()).toEqual(['\b'])
    expect(el.value).toBe('ec')
    expect(typedText()).toBe('ec')
  })

  it('Ctrl does not take what Backspace leaves of a composed word', async () => {
    await openTerminal()
    const el = field().element
    const composeTo = (data: string) => {
      const options = { data, inputType: 'insertCompositionText', bubbles: true }
      el.dispatchEvent(new InputEvent('beforeinput', options))
      el.value = data
      el.dispatchEvent(new InputEvent('input', options))
    }
    compose('start', '')
    composeTo('d')
    composeTo('df')
    await tap('key-ctrl')
    composeTo('d')
    await flushPromises()
    expect(inputs()).toEqual([])
    expect(typedText()).toBe('d')
    expect(isPressed('key-ctrl')).toBe(true)
  })

  it('Paste gives the terminal what the clipboard has, or says why it cannot', async () => {
    await openTerminal()
    const readText = vi.fn(() => Promise.resolve('ls -l'))
    vi.stubGlobal('navigator', Object.create(navigator, { clipboard: { value: { readText } } }))
    await field().setValue('half')
    expect(readText).not.toHaveBeenCalled()
    await tap('key-paste')
    expect(inputs()).toEqual(['ls -l'])
    expect(typedText()).toBe('half')

    readText.mockRejectedValueOnce(new Error('no'))
    await tap('key-paste')
    expect(toastState.text).toBe(
      "This browser doesn't let the page read the clipboard. Touch and hold the text field, then choose Paste.",
    )
    expect(inputs()).toHaveLength(1)
    expect(field().isVisible()).toBe(true)
  })

  it('Paste that cannot read the clipboard shows the text field it speaks of', async () => {
    await openTerminal()
    const readText = () => Promise.reject(new Error('no'))
    vi.stubGlobal('navigator', Object.create(navigator, { clipboard: { value: { readText } } }))
    await tap('direct-typing')
    expect(field().isVisible()).toBe(false)
    await tap('key-paste')
    expect(toastState.text).toContain('Touch and hold the text field')
    expect(field().isVisible()).toBe(true)
    expect(document.activeElement).toBe(field().element)
  })
})

describe('direct typing', () => {
  it('sends each key at once, and gives the text field back as it was', async () => {
    await openTerminal()
    await field().setValue('half')
    await tap('direct-typing')
    expect(isPressed('direct-typing')).toBe(true)
    expect(field().isVisible()).toBe(false)
    expect(document.activeElement).toBe(xterm().field)

    typeInto(xterm().field, 'v')
    await tap('key-ctrl')
    typeInto(xterm().field, 'w')
    await tap('key-ctrl')
    const onKeyboard = new KeyboardEvent('keydown', { key: 'c', bubbles: true, cancelable: true })
    xterm().field.dispatchEvent(onKeyboard)
    expect(onKeyboard.defaultPrevented).toBe(true)
    expect(inputs()).toEqual(['v', '\x17', '\x03'])
    expect(Object.values(localStorage).join()).not.toContain('v')

    await tap('direct-typing')
    expect(field().isVisible()).toBe(true)
    expect(typedText()).toBe('half')
    expect(document.activeElement).toBe(field().element)
    expect(xterm().field.disabled).toBe(true)
  })
})

describe('selecting by touch', () => {
  const panel = () => byTest('terminal-panel').element
  const writeText = vi.fn(() => Promise.resolve())

  beforeEach(async () => {
    writeText.mockReset().mockResolvedValue(undefined)
    vi.stubGlobal('navigator', Object.create(navigator, { clipboard: { value: { writeText } } }))
    await openTerminal()
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  })

  function touch(type: 'start' | 'move' | 'end', x = 0, y = 0): Event {
    const e = new Event(`touch${type}`, { bubbles: true, cancelable: true })
    const touches = type === 'end' ? [] : [{ clientX: x, clientY: y }]
    panel().dispatchEvent(Object.assign(e, { touches }))
    return e
  }

  async function hold(x: number, y: number) {
    touch('start', x, y)
    vi.advanceTimersByTime(500)
    await flushPromises()
  }

  async function tapPanel() {
    touch('start', 200, 200)
    const isTaken = touch('end').defaultPrevented
    if (!isTaken) await byTest('terminal-panel').trigger('click')
    await flushPromises()
    return isTaken
  }

  it('holding selects a word, dragging changes it, and a tap elsewhere only ends it', async () => {
    touch('start', 50, 60)
    vi.advanceTimersByTime(490)
    expect(xterm().selected).toBe('')
    touch('move', 53, 63)
    vi.advanceTimersByTime(10)
    const menu = new Event('contextmenu', { bubbles: true, cancelable: true })
    panel().dispatchEvent(menu)
    expect(menu.defaultPrevented).toBe(true)
    await flushPromises()
    expect(xterm().selected).toBe('the word at 50,60')
    expect(byTest('terminal-copy').text()).toBe('Copy')

    expect(touch('move', 90, 80).defaultPrevented).toBe(true)
    expect(xterm().selected).toBe('up to 90,80')
    expect(touch('end').defaultPrevented).toBe(true)
    expect(byTest('terminal-copy').exists()).toBe(true)

    expect(await tapPanel()).toBe(true)
    expect(xterm().selected).toBe('')
    expect(byTest('terminal-copy').exists()).toBe(false)
    expect(await tapPanel()).toBe(false)
    expect(inputs()).toEqual([])
  })

  it('moving first scrolls and selects nothing', () => {
    touch('start', 50, 300)
    touch('move', 50, 280)
    touch('move', 50, 250)
    vi.advanceTimersByTime(1000)
    touch('end')
    const scrolls = xterm().actionsAndByteCounts.slice(-2)
    expect(scrolls).toEqual(['scroll 20', 'scroll 30'])
    expect(xterm().selected).toBe('')
  })

  it('moving over a terminal wider than the screen shows the rest of it', async () => {
    socket().serverSend({ type: 'screen', cols: 200, rows: 50, mine: false })
    socket().serverSend({ type: 'screen-end' })
    await flushPromises()
    touch('start', 300, 300)
    touch('move', 220, 300)
    touch('end')
    expect(panel().firstElementChild!.scrollLeft).toBe(80)
    expect(xterm().selected).toBe('')
    expect(socket().sent.filter((m) => m.type === 'size')).toEqual([])
  })

  it('Copy copies and ends the selection, or says that it could not', async () => {
    await hold(50, 60)
    writeText.mockRejectedValueOnce(new Error('no'))
    await tap('terminal-copy')
    expect(toastState.text).toBe("Couldn't copy")
    expect(byTest('terminal-copy').exists()).toBe(true)

    await tap('terminal-copy')
    expect(writeText).toHaveBeenLastCalledWith('the word at 50,60')
    expect(xterm().selected).toBe('')
    expect(byTest('terminal-copy').exists()).toBe(false)
  })

  it('is not there on a computer', async () => {
    wrapper.unmount()
    vi.useRealTimers()
    setTouchPrimary(false)
    await openTerminal()
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    await hold(50, 60)
    expect(xterm().selected).toBe('')
  })
})

describe('the options of a terminal', () => {
  const T1 = '/api/terminals/T1'
  const asked = () =>
    calls
      .filter((c) => c.path.startsWith(T1) && c.method !== 'GET')
      .map(({ method, path, body }) => [method, path, ...(body ? [JSON.parse(body)] : [])])
  const updated = (over: Partial<Terminal>) => event('terminal.updated', aTerminal('T1', over))

  async function pick(name: string) {
    await tap('terminal-options')
    await tap(name)
    await settle()
  }

  async function rename(to: string) {
    const input = byTest('rename-input')
    await input.setValue(to)
    await input.trigger('keydown', { key: 'Enter' })
    await settle()
    updated({ name: to })
    await settle()
  }

  it.each([
    ['on a phone, in the bar on top', 390, 'narrow-title'],
    ['on a tablet, in the corner of the terminal', 1000, null],
  ])('Rename %s', async (_, width, title) => {
    setWidth(width)
    await openTerminal()
    answer(`PATCH ${T1}`, ok(aTerminal('T1', { name: 'build' })))
    await pick('terminal-rename')
    expect((byTest('rename-input').element as HTMLInputElement).value).toBe('Shell T1')
    await rename('build')
    expect(asked()).toEqual([['PATCH', T1, { name: 'build' }]])
    expect(byTest('rename-input').exists()).toBe(false)
    expect(byTest('terminal-corner').exists()).toBe(title === null)
    if (title !== null) expect(byTest(title).text()).toBe('build')
  })

  it('a tap on the name renames too', async () => {
    await openTerminal()
    answer(`PATCH ${T1}`, ok(aTerminal('T1', { name: 'logs' })))
    await tap('narrow-rename')
    await rename('logs')
    expect(byTest('narrow-title').text()).toBe('logs')
  })

  it('Pin and Unpin', async () => {
    await openTerminal()
    answer(`PATCH ${T1}`, ok(aTerminal('T1', { pinnedAt: 7 })), ok(aTerminal('T1')))
    await pick('terminal-pin')
    updated({ pinnedAt: 7 })
    await tap('terminal-options')
    expect(byTest('terminal-pin').text()).toBe('Unpin')
    await tap('terminal-pin')
    expect(asked()).toEqual([
      ['PATCH', T1, { pinned: true }],
      ['PATCH', T1, { pinned: false }],
    ])
  })

  it('End ends an idle terminal at once', async () => {
    await openTerminal()
    answer(`DELETE ${T1}`, { status: 204 })
    await pick('terminal-end')
    expect(asked()).toEqual([['DELETE', T1]])
    expect(byTest('terminal-tab').exists()).toBe(false)
  })

  it('End asks first when programs run in it', async () => {
    await openTerminal()
    const busy = { code: 'TERMINAL_BUSY', message: 'Busy.', programs: ['vim', 'npm'] }
    answer(`DELETE ${T1}`, { status: 409, body: { error: busy } })
    await pick('terminal-end')
    const question = byTest('end-terminal')
    expect(question.get('h2').text()).toBe('Shell T1 is still running')
    expect(question.text()).toContain('Ending it also ends these programs:')
    expect(question.findAll('li').map((li) => li.text())).toEqual(['vim', 'npm'])
    await question.findAll('button').find((b) => b.text() === 'Cancel')!.trigger('click')
    expect(byTest('end-terminal').exists()).toBe(false)
    expect(byTest('terminal-tab').exists()).toBe(true)

    await pick('terminal-end')
    answer(`DELETE ${T1}?force=1`, error(503, 'MACHINE_OFFLINE', 'It is offline.'), { status: 204 })
    await tap('end-terminal-yes')
    expect(byTest('end-terminal-error').text()).toBe('It is offline.')
    await tap('end-terminal-yes')
    await settle()
    expect(asked().at(-1)).toEqual(['DELETE', `${T1}?force=1`])
    expect(byTest('terminal-tab').exists()).toBe(false)
  })

  it('End says why it cannot', async () => {
    await openTerminal()
    answer(`DELETE ${T1}`, error(503, 'MACHINE_OFFLINE', 'It is offline.'))
    await pick('terminal-end')
    expect(byTest('terminal-options-error').text()).toBe('It is offline.')
    expect(byTest('terminal-tab').exists()).toBe(true)
  })

  it('are not there on a computer', async () => {
    setTouchPrimary(false)
    await openTerminal()
    expect(byTest('terminal-options').exists()).toBe(false)
  })
})

describe('direct typing with a keyboard that composes', () => {
  const isSent = () => new Promise((done) => setTimeout(done))

  async function composeDirectly(data: string) {
    await openTerminal()
    await tap('direct-typing')
    compose('start', '', xterm().field)
    compose('update', data, xterm().field)
    xterm().field.value = data
  }

  it.each([
    ['key-Tab', '\t'],
    ['key-Escape', '\x1b'],
    ['key-ctrl-c', '\x03'],
  ])('%s comes after the Latin word before it', async (key, sent) => {
    await composeDirectly('Doc')
    endsWhenLeft(xterm().field, 'Doc')
    await tap(key)
    await isSent()
    expect(inputs()).toEqual(['Doc', sent])
    expect(document.activeElement).toBe(xterm().field)
  })

  it('so does what follows Ctrl', async () => {
    await composeDirectly('foo')
    endsWhenLeft(xterm().field, 'foo')
    await tap('key-ctrl')
    await isSent()
    typeInto(xterm().field, 'w')
    expect(inputs()).toEqual(['foo', '\x17'])
  })

  it('the word is not lost when the text field comes back', async () => {
    await composeDirectly('foo')
    endsWhenLeft(xterm().field, 'foo')
    await tap('direct-typing')
    await isSent()
    await flushPromises()
    expect(inputs()).toEqual(['foo'])
    expect(document.activeElement).toBe(field().element)
  })

  it('a key waits for a character that is not finished', async () => {
    await composeDirectly('ㄋㄧ')
    await tap('key-Tab')
    await isSent()
    expect(inputs()).toEqual([])
    xterm().field.value = '你'
    compose('end', '你', xterm().field)
    await isSent()
    expect(inputs()).toEqual(['你', '\t'])
  })
})

it('Ctrl that is held leaves the name of a terminal alone', async () => {
  setWidth(1000)
  await openTerminal()
  await tap('key-ctrl')
  await tap('terminal-options')
  await tap('terminal-rename')
  const typing = new InputEvent('beforeinput', { data: 'c', bubbles: true, cancelable: true })
  byTest('rename-input').element.dispatchEvent(typing)
  expect(typing.defaultPrevented).toBe(false)
  expect(inputs()).toEqual([])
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
