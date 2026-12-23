// Signing in to an agent's account from Agent settings (PRD-45): following the sign-ins of a
// machine's agents (signIns.ts), then the row's button and steps. The clock is fake throughout.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Agent, AgentSignIn } from '../src/api'
import { lockNow, lockState, markUnlocked } from '../src/lock'
import { session } from '../src/session'
import { resetSessions } from '../src/sessions'
import {
  agentsAsked,
  agentsRead,
  removedAgents,
  resetSignIns,
  signInOf,
  startSignIn,
  watchSignIns,
} from '../src/signIns'
import { closeDialog, openAgentSettings } from '../src/ui'
import {
  answer,
  calls,
  error,
  lastSocket,
  later,
  open,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

beforeEach(() => {
  vi.useFakeTimers()
})
afterEach(() => {
  vi.useRealTimers()
})

const URL1 = 'https://example.com/authorize?n=1'

const signIn = (over: Partial<AgentSignIn> = {}): AgentSignIn => ({
  agentId: 'A1',
  attempt: 'T1',
  state: 'starting',
  url: null,
  code: null,
  incomplete: false,
  reason: null,
  ...over,
})
const paste = (over: Partial<AgentSignIn> = {}) =>
  signIn({ state: 'paste_code', url: URL1, ...over })
const ok = (body: unknown) => ({ status: 200, body })
const kept = (...signIns: AgentSignIn[]) => ok({ run: 'R1', signIns })
const keptIn = (run: string, ...signIns: AgentSignIn[]) => ok({ run, signIns })

const agent = (id = 'A1', over: Partial<Agent> = {}): Agent => ({
  id,
  name: 'work',
  kind: 'k',
  kindName: 'Some CLI',
  isDefaultDir: true,
  dirPath: '/h/.k',
  status: 'not_signed_in',
  hint: 'Sign in from Agent settings.',
  ...over,
})

const LIST = 'GET /api/agents/sign-ins'
const START = 'POST /api/agents/A1/sign-in'
/** Machine `a`'s `METHOD /path`. */
const onA = (key: string) => key.replace(' /api/', ' /api/machines/a/api/')

const asked = (key: string) => calls.filter((c) => `${c.method} ${c.path}` === key)
const pass = (ms: number) => vi.advanceTimersByTimeAsync(ms)
/** Lets what is under way settle, without moving the clock. */
const settled = async () => {
  for (let i = 0; i < 5; i++) await pass(0)
}

describe('following the sign-ins', () => {
  const stops: ((closed: boolean) => void)[] = []
  afterEach(() => {
    for (const stop of stops.splice(0)) stop(false)
  })

  /** Opens Agent settings of machine `m` as far as signIns.ts sees it. */
  async function watchOn(m = 'local') {
    const reload = vi.fn()
    const stop = watchSignIns(m, reload)
    stops.push(stop)
    await settled()
    return { reload, stop }
  }
  const agentsNow = (...agents: Agent[]) => agentsRead('local', agents, agentsAsked())
  const shown = (m = 'local', id = 'A1') => signInOf(m, id)

  it('it asks once a second only while one goes on', async () => {
    answer(LIST, kept())
    const first = await watchOn()
    expect(asked(LIST)).toHaveLength(1)
    await pass(5000)
    expect(asked(LIST)).toHaveLength(1)
    first.stop(true)

    const slow = later()
    answer(LIST, kept(paste()), slow.reply, kept(paste()), kept(signIn({ state: 'timed_out' })))
    calls.length = 0
    await watchOn()
    expect(asked(LIST)).toHaveLength(1)
    await pass(999)
    expect(asked(LIST)).toHaveLength(1)
    await pass(1)
    expect(asked(LIST)).toHaveLength(2)
    // The second is slow: no other one meanwhile, and the next a second after its answer.
    await pass(4000)
    expect(asked(LIST)).toHaveLength(2)
    slow.give(kept(paste()))
    await settled()
    await pass(999)
    expect(asked(LIST)).toHaveLength(2)
    await pass(1)
    expect(asked(LIST)).toHaveLength(3)
    // All over: no more.
    await pass(1000)
    expect(asked(LIST)).toHaveLength(4)
    await pass(5000)
    expect(asked(LIST)).toHaveLength(4)

    // Nor once Agent settings is closed.
    answer(LIST, kept(paste({ attempt: 'T2' })))
    const last = await watchOn()
    last.stop(true)
    calls.length = 0
    await pass(5000)
    expect(asked(LIST)).toHaveLength(0)
  })

  it('a sign-in started elsewhere is shown', async () => {
    answer(LIST, kept(paste()))
    await watchOn()
    expect(shown()).toEqual({
      state: 'paste_code',
      url: URL1,
      code: null,
      incomplete: false,
      reason: null,
    })
  })

  it('an answer asked for before the start is dropped', async () => {
    const old = later()
    answer(LIST, old.reply, kept(paste()))
    await watchOn()
    answer(START, ok(signIn()))
    await startSignIn('local', 'A1')
    old.give(kept())
    await settled()
    expect(shown()?.state).toBe('starting')
    await pass(1000)
    expect(shown()?.state).toBe('paste_code')
  })

  it('locking keeps the sign-in', async () => {
    answer(LIST, kept(paste()), error(423, 'LOCKED', 'Locked.'))
    const { stop } = await watchOn()
    await pass(1000)
    // Locking unmounts Agent settings and forgets the lists.
    stop(false)
    resetSessions()
    answer(LIST, 'pending')
    await watchOn()
    expect(shown()?.state).toBe('paste_code')
  })

  it('a restarted Hub is said so', async () => {
    answer(LIST, kept(paste()), keptIn('R2'))
    const { reload } = await watchOn()
    await pass(1000)
    expect(shown()).toMatchObject({ state: 'failed', reason: 'restarted' })
    expect(reload).toHaveBeenCalledTimes(1)
    agentsNow(agent())
    expect(shown()).toMatchObject({ state: 'failed', reason: 'restarted' })
    await pass(5000)
    expect(asked(LIST)).toHaveLength(2)
  })

  it('a restarted Hub is said so when no run is known', async () => {
    const old = later()
    answer(LIST, old.reply, kept())
    await watchOn()
    answer(START, ok(signIn()))
    await startSignIn('local', 'A1')
    old.give(kept())
    await pass(1000)
    expect(shown()).toMatchObject({ state: 'failed', reason: 'restarted' })
  })

  it('a result gone by itself is no failure', async () => {
    answer(LIST, kept(paste()), kept())
    const { reload } = await watchOn()
    await pass(1000)
    expect(shown()).toBeNull()
    expect(reload).toHaveBeenCalledTimes(1)
    agentsNow(agent())
    expect(shown()).toBeNull()
    expect(removedAgents('local')).toEqual([])
  })

  it('a lost machine is said so', async () => {
    const list = onA(LIST)
    const lost = { state: 'failed', reason: 'lost' }
    for (const code of ['MACHINE_OFFLINE', 'MACHINE_INCOMPATIBLE', 'MACHINE_NOT_FOUND']) {
      answer(list, kept(paste({ attempt: code })), error(502, code, 'No.'))
      const { stop } = await watchOn('a')
      expect(shown('a')?.state).toBe('paste_code')
      await pass(1000)
      expect(shown('a')).toMatchObject(lost)
      stop(true)
    }

    // Four in a row, then an answer: nothing happened. Then five.
    const no = error(502, 'MACHINE_UNREACHABLE', 'No.')
    answer(list, kept(paste()), no, no, no, no, kept(paste()), no, no, no, no, no)
    await watchOn('a')
    await pass(5000)
    expect(shown('a')?.state).toBe('paste_code')
    await pass(4000)
    expect(shown('a')?.state).toBe('paste_code')
    await pass(1000)
    expect(shown('a')).toMatchObject(lost)

    // Trying again ends the old one first, for a new link; when it cannot, it stays lost.
    const end = onA('DELETE /api/agents/A1/sign-in?attempt=T1')
    answer(end, no, { status: 204 })
    answer(onA(START), ok(signIn({ attempt: 'T2' })))
    await startSignIn('a', 'A1')
    expect(shown('a')).toMatchObject(lost)
    expect(asked(onA(START))).toHaveLength(0)
    answer(list, kept(paste({ attempt: 'T2' })))
    calls.length = 0
    await startSignIn('a', 'A1')
    expect(calls.map((c) => c.method)).toEqual(['DELETE', 'POST'])
    expect(shown('a')?.state).toBe('starting')
  })

  it('a lost sign-in that got through', async () => {
    const list = onA(LIST)
    const off = error(502, 'MACHINE_OFFLINE', 'No.')
    answer(list, kept(paste()), off, kept(paste()), kept(signIn({ state: 'succeeded' })))
    const { reload } = await watchOn('a')
    await pass(1000)
    expect(shown('a')).toMatchObject({ state: 'failed', reason: 'lost' })
    // Back, and still going on: its link is not offered again.
    await pass(1000)
    expect(shown('a')).toMatchObject({ state: 'failed', reason: 'lost' })
    await pass(1000)
    expect(shown('a')?.state).toBe('succeeded')
    expect(reload).toHaveBeenCalledTimes(1)
  })

  it('a lost sign-in that ended otherwise stays lost', async () => {
    const list = onA(LIST)
    const off = error(502, 'MACHINE_OFFLINE', 'No.')
    answer(list, kept(paste()), off, kept(signIn({ state: 'timed_out' })))
    await watchOn('a')
    await pass(10_000)
    expect(shown('a')).toMatchObject({ state: 'failed', reason: 'lost' })
    expect(asked(list)).toHaveLength(3)
  })

  it('a missed answer changes nothing', async () => {
    session.phase = 'ready'
    answer(LIST, kept(paste()), 'network-error', error(500, 'INTERNAL', 'No.'), kept(paste()))
    await watchOn()
    await pass(1000)
    expect(asked(LIST)).toHaveLength(2)
    expect(shown()?.state).toBe('paste_code')
    await pass(1000)
    expect(asked(LIST)).toHaveLength(3)
    expect(shown()?.state).toBe('paste_code')
    await pass(1000)
    expect(asked(LIST)).toHaveLength(4)
    expect(session.phase).toBe('ready')
  })

  it('the first answer missed is asked for again', async () => {
    session.phase = 'ready'
    answer(LIST, 'network-error', kept())
    await watchOn()
    await pass(5000)
    expect(asked(LIST)).toHaveLength(2)
  })

  it('a result seen is not shown again', async () => {
    const done = kept(signIn({ state: 'succeeded' }))
    answer(LIST, done)
    // Of another device, and not seen yet.
    const { stop } = await watchOn()
    agentsNow(agent())
    expect(shown()?.state).toBe('succeeded')
    stop(true)
    await watchOn()
    agentsNow(agent())
    expect(shown()).toBeNull()
  })

  it('a result is not lost with the lock', async () => {
    answer(LIST, kept(signIn({ state: 'succeeded' })))
    const { stop } = await watchOn()
    agentsNow(agent())
    stop(false)
    await watchOn()
    expect(shown()?.state).toBe('succeeded')
  })

  it('signing out forgets', async () => {
    answer('GET /api/auth/state', state(true, true))
    answer(LIST, kept(paste()))
    await open('/')
    const { stop } = await watchOn()
    expect(shown()?.state).toBe('paste_code')
    const start = later()
    answer('POST /api/agents/A2/sign-in', start.reply)
    const starting = startSignIn('local', 'A2')
    stop(false)
    session.signedIn = false
    await settled()
    expect(shown()).toBeNull()
    // Nor does an answer that comes late bring one back.
    start.give(ok(paste({ agentId: 'A2' })))
    await starting
    expect(shown('local', 'A2')).toBeNull()
  })

  it('only agents asked for later tell of a removed one', async () => {
    answer(LIST, kept(paste()))
    agentsNow(agent())
    const before = agentsAsked()
    await watchOn()
    agentsRead('local', [], before)
    expect(removedAgents('local')).toEqual([])
    expect(shown()?.state).toBe('paste_code')
    agentsNow()
    expect(removedAgents('local')).toEqual([{ agentId: 'A1', name: 'work' }])
    // Not asked about any more.
    calls.length = 0
    await pass(5000)
    expect(asked(LIST)).toHaveLength(0)
  })
})

describe('signing in from Agent settings', () => {
  const CODE = 'POST /api/agents/A1/sign-in/code'
  const END = 'DELETE /api/agents/A1/sign-in?attempt=T1'
  const AGENTS = 'GET /api/agents'
  const INCOMPLETE = 'That code is not complete. Copy all of it and paste it again.'
  const agents = (...list: Agent[]) => ok({ agents: list, defaultAgentId: null })

  /** Signed in on /, with Agent settings of machine `m` open. */
  async function opened(m = 'local') {
    answer('GET /api/auth/state', state(true, true))
    await open('/')
    openAgentSettings(m)
    await settled()
  }
  async function reopen() {
    closeDialog()
    await settled()
    openAgentSettings()
    await settled()
  }

  const rows = () => wrapper.findAll('[data-test=agent]')
  const row = (i = 0) => rows()[i]!
  const buttons = (i = 0) =>
    row(i)
      .findAll('button')
      .map((b) => b.text())
  const press = async (text: string, i = 0) => {
    const b = row(i)
      .findAll('button')
      .find((x) => x.text() === text)
    if (!b) throw new Error(`no button "${text}" in row ${i}`)
    ;(b.element as HTMLElement).focus()
    await b.trigger('click')
    await settled()
  }
  const steps = (i = 0) => row(i).find('[data-test=sign-in-steps]')
  const stepButtons = (i = 0) =>
    steps(i)
      .findAll('button')
      .map((b) => b.text())
  const text = (i = 0) => steps(i).find('[data-test=sign-in-text]').text()
  const field = (i = 0) => steps(i).find<HTMLInputElement>('[data-test=sign-in-field]')
  const incomplete = () => steps().find('[data-test=sign-in-incomplete]')
  const focused = () => document.activeElement as HTMLElement
  const signInButton = (i = 0) => row(i).find('[data-test=sign-in]')
  /** Pastes `code` in the field and presses Enter in it. */
  async function send(code: string) {
    field().element.focus()
    await field().setValue(code)
    await field().trigger('submit')
    await settled()
  }

  it('every agent has Sign in', async () => {
    answer(
      AGENTS,
      agents(
        agent('A1', { status: 'ok', hint: null }),
        agent('A2'),
        agent('A3', { status: 'cli_not_found', hint: 'Install it.' }),
        agent('A4', { status: 'dir_missing', hint: 'Restore it.' }),
      ),
    )
    await opened()
    expect(rows().map((_, i) => signInButton(i).text())).toEqual(Array(4).fill('Sign in'))
    expect(rows().map((_, i) => signInButton(i).attributes('disabled') === undefined)).toEqual([
      true,
      true,
      false,
      false,
    ])
    const hints = rows().map((r) => r.find('[data-test=hint]'))
    expect(hints.map((h) => (h.exists() ? h.text() : null))).toEqual([
      null,
      null,
      'Install it.',
      'Restore it.',
    ])
    expect(wrapper.find('[role=dialog]').text()).not.toMatch(/sign out/i)
  })

  it('a code is pasted', async () => {
    const start = later()
    answer(AGENTS, agents(agent()))
    answer(START, start.reply)
    await opened()
    await press('Sign in')
    expect(asked(START)).toHaveLength(1)
    // Before the core answered.
    expect(text()).toBe('Starting sign-in…')
    expect(stepButtons()).toEqual(['Cancel'])
    expect(buttons()).not.toContain('Sign in')

    answer(LIST, kept(paste()))
    start.give(ok(signIn()))
    await settled()
    expect(text()).toBe('Starting sign-in…')
    await pass(1000)
    expect(text()).toBe('Open the sign-in page, then paste the code it gives you.')
    const link = steps().find('a')
    expect(link.text()).toBe('Open sign-in page')
    expect(link.attributes()).toMatchObject({
      href: URL1,
      target: '_blank',
      rel: 'noopener noreferrer',
    })
    expect(stepButtons()).toEqual(['Copy link', 'Continue', 'Cancel'])
    expect(field().attributes()).toMatchObject({
      'aria-label': 'Paste code',
      autocomplete: 'off',
      spellcheck: 'false',
    })
    const go = () => steps().find('button[type=submit]')
    expect(go().attributes('disabled')).toBeDefined()
    await field().setValue('abc')
    expect(go().attributes('disabled')).toBeUndefined()

    const slow = later()
    answer(CODE, { status: 204 })
    answer(LIST, slow.reply, kept(signIn({ state: 'succeeded' })))
    calls.length = 0
    await send('abc#def')
    expect(JSON.parse(asked(CODE)[0]!.body!)).toEqual({ attempt: 'T1', code: 'abc#def' })
    // At once, and asked again at once.
    expect(text()).toBe('Checking the code…')
    expect(stepButtons()).toEqual(['Cancel'])
    expect(asked(LIST)).toHaveLength(1)
    slow.give(kept(signIn({ state: 'checking' })))
    await settled()
    const read = asked(AGENTS).length
    answer(AGENTS, agents(agent('A1', { status: 'ok', hint: null })))
    await pass(1000)
    expect(text()).toBe('Signed in.')
    expect(stepButtons()).toEqual([])
    expect(buttons()).toContain('Sign in')
    expect(asked(AGENTS)).toHaveLength(read + 1)
    expect(row().find('[data-test=status]').text()).toBe('Ready')
    // Nothing of it is kept in the browser.
    expect(JSON.stringify({ ...localStorage, ...sessionStorage })).not.toMatch(/abc|example\.com/)
  })

  it('a code is entered on the page', async () => {
    answer(AGENTS, agents(agent()))
    answer(START, ok(signIn()))
    await opened()
    answer(
      LIST,
      kept(signIn({ state: 'enter_code', url: URL1, code: 'WXYZ-1234' })),
      kept(signIn({ state: 'succeeded' })),
    )
    await press('Sign in')
    await pass(1000)
    expect(text()).toBe('Open the sign-in page and enter this code.')
    expect(steps().find('[data-test=sign-in-code]').text()).toBe('WXYZ-1234')
    expect(steps().find('a').attributes('href')).toBe(URL1)
    expect(stepButtons()).toEqual(['Copy code', 'Cancel'])
    expect(steps().find('input').exists()).toBe(false)
    const writeText = vi.fn(() => Promise.resolve())
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
    await press('Copy code')
    expect(writeText).toHaveBeenCalledWith('WXYZ-1234')
    Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true })
    await pass(1000)
    expect(text()).toBe('Signed in.')
  })

  it('an incomplete code stays on the step', async () => {
    answer(AGENTS, agents(agent()))
    answer(LIST, kept(paste()))
    answer(CODE, { status: 204 }, error(400, 'BAD_REQUEST', 'No.'), { status: 204 })
    await opened()
    answer(LIST, kept(paste({ incomplete: true })))
    await send('ab')
    expect(incomplete().text()).toBe(INCOMPLETE)
    expect(steps().find('a').attributes('href')).toBe(URL1)
    expect(field().element.value).toBe('')
    expect(focused()).toBe(field().element)

    // Refused at once; the core's next answer does not take the message away.
    answer(LIST, kept(paste()))
    await pass(1000)
    expect(incomplete().exists()).toBe(false)
    await send('ab')
    expect(incomplete().text()).toBe(INCOMPLETE)
    expect(field().element.value).toBe('')
    expect(focused()).toBe(field().element)
    await pass(2000)
    expect(incomplete().text()).toBe(INCOMPLETE)
    answer(LIST, kept(signIn({ state: 'checking' })), kept(paste()))
    await send('ab#cd')
    expect(text()).toBe('Checking the code…')
    await pass(1000)
    expect(incomplete().exists()).toBe(false)
  })

  it('each failure says why', async () => {
    answer(AGENTS, agents(agent()))
    const ends: [Partial<AgentSignIn>, string][] = [
      [
        { state: 'failed', reason: 'code_not_accepted' },
        'Sign-in failed. The code was not accepted.',
      ],
      [{ state: 'failed', reason: 'no_link' }, 'Sign-in failed. The agent gave no sign-in link.'],
      [{ state: 'failed', reason: 'stopped' }, "Sign-in failed. The agent's sign-in stopped."],
      [{ state: 'timed_out' }, 'Sign-in timed out after 15 minutes.'],
    ]
    await opened()
    answer(START, ok(signIn({ attempt: 'E0' })))
    await press('Sign in')
    for (const [i, [end, says]] of ends.entries()) {
      answer(LIST, kept(signIn({ ...end, attempt: `E${i}` })))
      await pass(1000)
      expect(text()).toBe(says)
      expect(stepButtons()).toEqual(['Try again'])
      expect(buttons()).not.toContain('Sign in')
      answer(START, ok(signIn({ attempt: `E${i + 1}` })))
      await press('Try again')
      expect(asked(START)).toHaveLength(i + 2)
      expect(text()).toBe('Starting sign-in…')
    }
    expect(calls.filter((c) => c.method === 'DELETE')).toEqual([])
  })

  it('cancelling goes back', async () => {
    answer(AGENTS, agents(agent()))
    answer(LIST, kept(paste()))
    answer(END, { status: 204 })
    await opened()
    answer(LIST, 'pending')
    calls.length = 0
    await press('Cancel')
    expect(asked(END)).toHaveLength(1)
    expect(steps().exists()).toBe(false)
    expect(buttons()).toContain('Sign in')
    expect(asked(LIST)).toHaveLength(1)
  })

  it('another device cancels', async () => {
    answer(AGENTS, agents(agent()))
    answer(LIST, kept(paste()), kept(signIn({ state: 'cancelled' })))
    await opened()
    expect(steps().exists()).toBe(true)
    await pass(1000)
    expect(steps().exists()).toBe(false)
    expect(buttons()).toContain('Sign in')
  })

  it('cancelling before the core answered', async () => {
    const start = later()
    answer(AGENTS, agents(agent()))
    answer(START, start.reply)
    answer(END, { status: 204 })
    await opened()
    await press('Sign in')
    await press('Cancel')
    expect(asked(END)).toHaveLength(0)
    start.give(ok(signIn()))
    await settled()
    expect(asked(END)).toHaveLength(1)
    expect(steps().exists()).toBe(false)
  })

  it('locking keeps the step and what came of it', async () => {
    answer(AGENTS, agents(agent()))
    answer(LIST, kept(paste()), error(423, 'LOCKED', 'Locked.'))
    await opened()
    await pass(1000)
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    expect(lockState.locked).toBe(true)
    answer(LIST, kept(paste()), kept(signIn({ state: 'succeeded' })))
    markUnlocked()
    await settled()
    expect(text()).toBe('Open the sign-in page, then paste the code it gives you.')
    await pass(1000)
    expect(text()).toBe('Signed in.')
    lockNow()
    await settled()
    markUnlocked()
    await settled()
    expect(text()).toBe('Signed in.')
  })

  it('a Hub restarted while locked is said so', async () => {
    answer(AGENTS, agents(agent()))
    answer(LIST, kept(paste()))
    await opened()
    lockNow()
    await settled()
    answer(LIST, keptIn('R2'))
    markUnlocked()
    await settled()
    expect(text()).toBe('Sign-in failed. The Hub was restarted.')
    expect(stepButtons()).toEqual(['Try again'])
  })

  it('a machine lost when starting is said so', async () => {
    withMachineA()
    for (const code of ['MACHINE_OFFLINE', 'MACHINE_UNREACHABLE']) {
      answer(onA(START), error(502, code, 'No.'), ok(signIn()))
      await opened('a')
      calls.length = 0
      await press('Sign in')
      expect(text()).toBe('Sign-in failed. The connection to this machine was lost.')
      await press('Try again')
      expect(calls.map((c) => c.method).filter((x) => x !== 'GET')).toEqual(['POST', 'POST'])
      expect(text()).toBe('Starting sign-in…')
      wrapper.unmount()
      resetSignIns()
      closeDialog()
    }
  })

  it('errors of the sign-in calls', async () => {
    answer(AGENTS, agents(agent()))
    answer(LIST, kept(paste()))
    answer(CODE, 'network-error', error(409, 'SIGN_IN_CHANGED', 'No.'))
    answer(END, 'network-error')
    await opened()
    // Not reached: nothing changes, and the code is still there.
    await send('ab#cd')
    await press('Cancel')
    expect(field().element.value).toBe('ab#cd')
    expect(session.phase).toBe('ready')

    // Another one: what the core has now is shown at once.
    answer(LIST, kept(signIn({ state: 'timed_out' })))
    calls.length = 0
    await field().trigger('submit')
    await settled()
    expect(asked(LIST)).toHaveLength(1)
    expect(text()).toBe('Sign-in timed out after 15 minutes.')

    // It cannot sign in: the list says why, or has the agent no more.
    answer(START, error(409, 'CANNOT_SIGN_IN', 'No.'))
    answer(AGENTS, agents(agent('A1', { status: 'cli_not_found', hint: 'Install it.' })))
    await press('Try again')
    expect(steps().exists()).toBe(false)
    expect(row().find('[data-test=hint]').text()).toBe('Install it.')
    answer(AGENTS, agents(agent()))
    await reopen()
    answer(START, error(404, 'NOT_FOUND', 'No.'))
    answer(AGENTS, agents())
    await press('Sign in')
    expect(rows()).toHaveLength(0)
    expect(wrapper.find('[data-test=removed-agent]').exists()).toBe(false)
  })

  it('focus follows the steps', async () => {
    answer(AGENTS, agents(agent()))
    answer(START, ok(signIn()))
    answer(END, { status: 204 })
    answer(CODE, { status: 204 })
    await opened()
    answer(LIST, kept(paste()))
    await press('Sign in')
    expect(focused()).toBe(steps().element)
    await pass(1000)
    expect(field().exists()).toBe(true)
    expect(focused()).toBe(steps().element)
    answer(LIST, kept(signIn({ state: 'cancelled' })))
    await press('Cancel')
    expect(focused()).toBe(signInButton().element)

    for (const end of ['failed', 'timed_out'] as const) {
      const attempt = `F-${end}`
      answer(START, ok(signIn({ attempt })))
      answer(LIST, kept(signIn({ state: end, attempt })))
      await press(end === 'failed' ? 'Sign in' : 'Try again')
      expect(focused()).toBe(steps().element)
      await pass(1000)
      expect(focused().textContent!.trim()).toBe('Try again')
    }

    answer(START, ok(signIn({ attempt: 'T3' })))
    answer(LIST, kept(paste({ attempt: 'T3' })))
    await press('Try again')
    await pass(1000)
    answer(
      LIST,
      kept(signIn({ state: 'checking', attempt: 'T3' })),
      kept(paste({ incomplete: true, attempt: 'T3' })),
    )
    await send('ab')
    expect(focused()).toBe(steps().element)
    await pass(1000)
    expect(focused()).toBe(field().element)
    // Once: the same answer again does not move it.
    const cancel = steps()
      .findAll('button')
      .find((b) => b.text() === 'Cancel')!.element as HTMLElement
    cancel.focus()
    await pass(1000)
    expect(focused()).toBe(cancel)
    answer(LIST, kept(signIn({ state: 'succeeded', attempt: 'T3' })))
    await pass(1000)
    expect(focused()).toBe(signInButton().element)
  })

  it('focus elsewhere stays', async () => {
    answer(AGENTS, agents(agent(), agent('A2', { name: 'other' })))
    const ends = {
      succeeded: signIn({ state: 'succeeded' }),
      failed: signIn({ state: 'failed', reason: 'stopped' }),
      incomplete: paste({ incomplete: true }),
    }
    for (const end of Object.values(ends)) {
      for (const where of ['other row', 'Remove', 'renaming']) {
        answer(LIST, kept(signIn({ state: 'checking' })), kept(end))
        await opened()
        const button = (i: number, name: string) =>
          row(i)
            .findAll('button')
            .find((b) => b.text() === name)!
        if (where === 'renaming') {
          await press('Rename')
          await row().find('[data-test=rename-input]').setValue('half a na')
        } else {
          ;(button(where === 'Remove' ? 0 : 1, 'Remove').element as HTMLElement).focus()
        }
        const before = focused()
        expect(before).not.toBe(document.body)
        await pass(1000)
        expect(text()).not.toBe('Checking the code…')
        expect(focused()).toBe(before)
        if (where === 'renaming') expect((before as HTMLInputElement).value).toBe('half a na')
        wrapper.unmount()
        resetSignIns()
        closeDialog()
      }
    }
  })

  it('typing survives a reload of the list', async () => {
    answer(AGENTS, agents(agent()))
    answer(LIST, kept(paste()))
    await opened()
    await field().setValue('half')
    const li = row().element
    const input = field().element
    const same = () => {
      expect(row().element).toBe(li)
      expect(field().element).toBe(input)
      expect(input.value).toBe('half')
    }
    await press('Rename')
    expect(row().find('[data-test=rename-input]').exists()).toBe(true)
    // Not in the renaming form, whose Enter saves the name.
    expect(steps().element.closest('form')).toBeNull()
    same()
    await press('Cancel')

    const refresh = () =>
      wrapper
        .findAll('[role=dialog] button')
        .find((b) => ['Refresh', 'Retry'].includes(b.text()))!
    answer(AGENTS, agents(agent('A1', { name: 'new' })))
    await refresh().trigger('click')
    await settled()
    expect(row().find('[data-test=name]').text()).toBe('new')
    same()
    answer(AGENTS, error(404, 'NOT_FOUND', 'No.'))
    await refresh().trigger('click')
    await settled()
    expect(wrapper.find('[data-test=list-failed]').exists()).toBe(true)
    answer(AGENTS, agents(agent()))
    await wrapper.find('[data-test=list-failed] button').trigger('click')
    await settled()
    same()

    // In the background a failure is not even told.
    answer(LIST, kept(paste(), signIn({ agentId: 'A2', attempt: 'T2', state: 'succeeded' })))
    answer(AGENTS, error(404, 'NOT_FOUND', 'No.'))
    const read = asked(AGENTS).length
    await pass(1000)
    expect(asked(AGENTS)).toHaveLength(read + 1)
    expect(wrapper.find('[data-test=list-failed]').exists()).toBe(false)
    same()
  })

  function withMachineA(...list: Agent[]) {
    const box = {
      id: 'a',
      name: 'box',
      target: 'u@box',
      os: 'linux',
      state: 'connected',
      reason: null,
      actions: [],
      warnings: [],
      compatible: true,
      remoteVersion: '0.8.0',
      remoteApi: 1,
    }
    answer('GET /api/machines', ok({ machines: [box], configHosts: [] }))
    answer(onA('GET /api/sessions'), ok({ sessions: [], seq: 0, run: 'Ra' }))
    answer(onA('GET /api/quotas'), ok({ seq: 0, quotas: [] }))
    answer(onA(AGENTS), agents(...(list.length ? list : [agent()])))
    answer(onA('GET /api/agent-kinds'), ok({ kinds: [] }))
    answer(onA('GET /api/agents/scan'), ok({ clis: [], candidates: [] }))
  }

  it('each row and machine on its own', async () => {
    withMachineA(agent(), agent('A2', { name: 'other' }))
    answer(onA(START), ok(signIn()))
    answer(onA('POST /api/agents/A2/sign-in'), ok(signIn({ agentId: 'A2', attempt: 'T2' })))
    answer(onA(CODE), { status: 204 })
    answer(onA('DELETE /api/agents/A2/sign-in?attempt=T2'), { status: 204 })
    await opened('a')
    calls.length = 0
    const two = signIn({ agentId: 'A2', attempt: 'T2', state: 'enter_code', url: URL1, code: 'C' })
    answer(onA(LIST), kept(paste(), two))
    await press('Sign in', 0)
    await press('Sign in', 1)
    await pass(1000)
    expect(text(0)).toBe('Open the sign-in page, then paste the code it gives you.')
    expect(text(1)).toBe('Open the sign-in page and enter this code.')
    answer(onA(LIST), kept(signIn({ state: 'checking' }), two))
    await send('ab#cd')
    expect(text(0)).toBe('Checking the code…')
    expect(text(1)).toBe('Open the sign-in page and enter this code.')
    answer(onA(LIST), kept(signIn({ state: 'checking' }), { ...two, state: 'cancelled' }))
    await press('Cancel', 1)
    expect(steps(0).exists()).toBe(true)
    expect(steps(1).exists()).toBe(false)
    const paths = calls.map((c) => c.path).filter((p) => p.includes('/agents'))
    expect(paths.filter((p) => !p.startsWith('/api/machines/a/api/agents'))).toEqual([])
    // This machine's agent of the same id has none.
    closeDialog()
    await settled()
    answer(AGENTS, agents(agent()))
    openAgentSettings()
    await settled()
    expect(steps().exists()).toBe(false)
  })

  it('the row turns Ready', async () => {
    withMachineA()
    answer(AGENTS, agents(agent()))
    await opened()
    const account = async (machine: string, seq: number) => {
      const data = { agentId: 'A1' }
      lastSocket().serverSend({ machine, seq, type: 'agent.account', session: null, data })
      await settled()
    }
    expect(row().find('[data-test=status]').text()).toBe('Not signed in')
    answer(AGENTS, agents(agent('A1', { status: 'ok', hint: null })))
    calls.length = 0
    await account('a', 50)
    expect(asked(AGENTS)).toHaveLength(0)
    expect(row().find('[data-test=status]').text()).toBe('Not signed in')
    await account('local', 51)
    expect(row().find('[data-test=status]').text()).toBe('Ready')
    // Closed, it reads no more: only the sidebar's list does.
    closeDialog()
    await settled()
    calls.length = 0
    await account('local', 52)
    expect(asked(AGENTS)).toHaveLength(1)
  })

  it('a start that fails otherwise', async () => {
    const no = error(500, 'INTERNAL', 'No.')
    withMachineA()
    answer(AGENTS, agents(agent()))
    answer(START, no)
    answer(onA(START), no)
    for (const [m, key] of [
      ['local', START],
      ['a', onA(START)],
    ] as const) {
      await opened(m)
      await press('Sign in')
      expect(text()).toBe("Sign-in failed. The agent's sign-in stopped.")
      expect(stepButtons()).toEqual(['Try again'])
      await press('Try again')
      expect(asked(key)).toHaveLength(2)
      expect(session.phase).toBe('ready')
      wrapper.unmount()
      closeDialog()
    }
  })

  it('a removed agent is said so', async () => {
    const says = 'work: Sign-in failed. This agent was removed.'
    const said = () => wrapper.findAll('[data-test=removed-agent]').map((p) => p.text())
    // While open: the core has its sign-in no more, and the list has not the agent.
    answer(AGENTS, agents(agent()))
    answer(LIST, kept(paste()), kept())
    await opened()
    answer(AGENTS, agents())
    await pass(1000)
    expect(said()).toEqual([says])
    expect(wrapper.find('[data-test=empty]').exists()).toBe(true)
    lockNow()
    await settled()
    markUnlocked()
    await settled()
    expect(said()).toEqual([says])
    await reopen()
    expect(said()).toEqual([])

    // While locked, with the Hub started again too.
    answer(AGENTS, agents(agent(), agent('A2', { name: 'other' })))
    answer(LIST, kept(paste({ attempt: 'T2' })))
    await reopen()
    lockNow()
    await settled()
    answer(LIST, keptIn('R2'))
    answer(AGENTS, agents(agent('A2', { name: 'other' })))
    markUnlocked()
    await settled()
    expect(said()).toEqual([says])
    expect(rows()).toHaveLength(1)

    // Without a sign-in there is nothing to say.
    await reopen()
    answer(AGENTS, agents())
    await reopen()
    expect(rows()).toHaveLength(0)
    expect(said()).toEqual([])
  })
})
