import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { API_VERSION, type MachineView, type Session } from '../src/api'
import { lockNow } from '../src/lock'
import { onRemoteTick } from '../src/remoteClock'
import { session } from '../src/session'
import { decideMe } from '../src/windows/me'
import { stopMessages } from '../src/windows/messages'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { addRightView, showRight } from '../src/workspace/rightView'
import { openSession } from '../src/workspace/tabs'
import { useAnyCore } from './any-core'
import { box } from './file-tab-helpers'
import { serveItems } from './split-helpers'
import { hello } from './tree-helpers'
import {
  answer,
  calls,
  error,
  later,
  open,
  sessionOf,
  settle,
  signIn,
  signOut,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()
useAnyCore()

const MINUTE = 60_000
const inGit = (id: string, cwd: string, kind: 'main' | 'plain' = 'main'): Session => {
  const s = sessionOf(id, { cwd })
  return { ...s, folder: { ...s.folder, kind, branch: 'main', head: '5842fd2' } }
}
const fetches = () =>
  calls
    .filter((c) => c.path.endsWith('/api/git/fetch'))
    .map((c) => [c.path, (JSON.parse(c.body!) as { folder: string }).folder])
const HERE = '/api/git/fetch'
const FETCH = `POST ${HERE}`

let heard: string[] = []
let ends: (() => void)[] = []

function served(list: Session[], machine: Partial<MachineView> = {}, there: Session[] = []) {
  answer('GET /api/auth/state', state(true, true, API_VERSION, { lockAfterSecs: 36_000 }))
  answer('GET /api/sessions', { status: 200, body: { sessions: list, seq: 0, run: 'R' } })
  for (const s of list) serveItems(s.id, [], s)
  const machines = [box({ features: ['files', 'git-changes'], ...machine })]
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
  answer('GET /api/machines/m1/api/sessions', { status: 200, body: { sessions: there, seq: 0, run: 'A' } })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
  for (const s of there) answer(`GET /api/machines/m1/api/sessions/${s.id}/items`, 'pending')
}
const TWO = [inGit('S1', '/w/one'), inGit('S2', '/w/two')]

async function begin(path: string) {
  await open(path)
  await hello({ m1: 'A' })
}
async function pass(ms: number) {
  await vi.advanceTimersByTimeAsync(ms)
  await settle()
}
function visibility(value: DocumentVisibilityState) {
  vi.spyOn(document, 'visibilityState', 'get').mockReturnValue(value)
  document.dispatchEvent(new Event('visibilitychange'))
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'] })
  Object.defineProperty(window, 'innerWidth', { value: 1600, configurable: true })
  resetRightPanel()
  heard = []
  ends = [
    onRemoteTick((why) => heard.push(why)),
    addRightView({
      id: 'pulls',
      icon: 'commit',
      label: 'Pulls',
      count: () => 0,
      countLabel: () => '',
      shown: () => true,
      component: { render: () => null },
    }),
  ]
})
afterEach(() => {
  for (const end of ends) end()
  closeRightPanel()
  wrapper.unmount()
  vi.restoreAllMocks()
  vi.useRealTimers()
  Object.defineProperty(window, 'innerWidth', { value: 1024, configurable: true })
})

describe('ticks', () => {
  it('at sign-in, and every 5 minutes after', async () => {
    served(TWO)
    answer('GET /api/auth/state', state(true, false))
    await open('/sessions/S1')
    await pass(6 * MINUTE)
    expect(heard).toEqual([])
    expect(fetches()).toEqual([])

    served(TWO)
    answer('POST /api/auth/login', { status: 204 })
    await signIn('secret')
    await hello({ m1: 'A' })
    openSession('local', 'S1')
    await settle()
    expect(heard).toEqual(['tick'])
    const before = fetches().length
    await pass(5 * MINUTE - 1000)
    expect(heard).toHaveLength(1)
    await pass(1000)
    expect(heard).toEqual(['tick', 'tick'])
    expect(fetches()).toHaveLength(before + 1)
    expect(fetches().at(-1)).toEqual([HERE, '/w/one'])
  })

  it('asks for the conversation of the page once its list is there', async () => {
    served(TWO)
    const list = later()
    answer('GET /api/sessions', list.reply)
    await open('/sessions/S1')
    expect(heard).toEqual(['tick'])
    expect(fetches()).toEqual([])
    list.give({ status: 200, body: { sessions: TWO, seq: 0, run: 'R' } })
    await settle()
    expect(fetches()).toEqual([[HERE, '/w/one']])
    expect(heard).toEqual(['tick'])
  })

  it('every minute while the pull requests are looked at', async () => {
    served(TWO)
    await begin('/sessions/S1')
    showRight('pulls')
    await settle()
    heard = []
    await pass(3 * MINUTE)
    expect(heard).toEqual(['tick', 'tick', 'tick'])

    visibility('hidden')
    await pass(5 * MINUTE - 1000)
    expect(heard).toHaveLength(3)
    await pass(1000)
    expect(heard).toHaveLength(4)

    visibility('visible')
    await pass(MINUTE)
    expect(heard).toHaveLength(5)
    showRight('files')
    await pass(4 * MINUTE)
    expect(heard).toHaveLength(5)
    await pass(MINUTE)
    expect(heard).toHaveLength(6)
  })

  it('stops while locked', async () => {
    served(TWO)
    await begin('/sessions/S1')
    heard = []
    const locked = { lockAfterSecs: 36_000, locked: true }
    answer('GET /api/auth/state', state(true, true, API_VERSION, locked))
    void lockNow()
    await pass(11 * MINUTE)
    expect(heard).toEqual([])
    expect(fetches()).toHaveLength(1)
  })

  it('stops when signed out', async () => {
    served(TWO)
    answer('POST /api/auth/logout', { status: 204 })
    await begin('/sessions/S1')
    heard = []
    await signOut()
    await pass(11 * MINUTE)
    expect(heard).toEqual([])
    expect(fetches()).toHaveLength(1)
  })
})

describe('at once when something opens', () => {
  it('the pull requests, Git, and another conversation while Git is open', async () => {
    served(TWO)
    await begin('/sessions/S1')
    await pass(4 * MINUTE)
    heard = []
    showRight('pulls')
    await settle()
    expect(heard).toEqual(['opened'])
    showRight('git')
    await settle()
    expect(heard).toEqual(['opened', 'opened'])
    openSession('local', 'S2')
    await settle()
    expect(heard).toEqual(['opened', 'opened', 'opened'])
    expect(fetches().at(-1)).toEqual([HERE, '/w/two'])

    await pass(5 * MINUTE - 1000)
    expect(heard).toHaveLength(3)
    await pass(1000)
    expect(heard.slice(3)).toEqual(['tick'])
  })

  it('not another conversation while Git is not open', async () => {
    served(TWO)
    await begin('/sessions/S1')
    heard = []
    openSession('local', 'S2')
    await settle()
    expect(heard).toEqual([])
    expect(fetches()).toEqual([[HERE, '/w/one']])
  })
})

describe('what is not asked', () => {
  it.each<[string, string, () => void]>([
    ['not in git', '/sessions/S1', () => served([inGit('S1', '/w/one', 'plain')])],
    ['no conversation', '/', () => served([])],
    ['offline', '/m/m1/sessions/R1', () => served([], { state: 'offline' }, [inGit('R1', '/r')])],
    ['too old', '/m/m1/sessions/R1', () => served([], { features: ['files'] }, [inGit('R1', '/r')])],
  ])('%s: no fetch, but the rest is told', async (_, path, serve) => {
    serve()
    await begin(path)
    await pass(5 * MINUTE)
    expect(heard).toEqual(['tick', 'tick'])
    expect(fetches()).toEqual([])
  })

  it('a fetch that fails shows nothing', async () => {
    served(TWO)
    answer(FETCH, 'network-error', error(500, 'INTERNAL', 'Something broke.'), 'pending')
    await begin('/sessions/S1')
    await pass(5 * MINUTE)
    expect(fetches()).toHaveLength(2)
    expect(session.phase).toBe('ready')
    expect(wrapper.find('[role=alert]').exists()).toBe(false)
    expect(wrapper.text()).not.toContain('Something broke.')
  })

  it('the same folder while its last one is not back', async () => {
    served(TWO)
    const slow = later()
    answer(FETCH, slow.reply, { status: 200, body: { problem: null } })
    await begin('/sessions/S1')
    showRight('git')
    await settle()
    expect(heard).toEqual(['tick', 'opened'])
    expect(fetches()).toHaveLength(1)
    slow.give({ status: 200, body: { problem: null } })
    await settle()
    await pass(5 * MINUTE)
    expect(fetches()).toHaveLength(2)
  })
})

describe("another machine's folder", () => {
  it('is asked of that machine', async () => {
    served([], {}, [inGit('R1', '/r/app')])
    await begin('/m/m1/sessions/R1')
    expect(fetches()).toEqual([['/api/machines/m1/api/git/fetch', '/r/app']])
  })
})

describe('a detached window', () => {
  it('has no clock', async () => {
    window.name = `alweice.${'a'.repeat(32)}.${'b'.repeat(32)}`
    await decideMe()
    served(TWO)
    await begin('/sessions/S1')
    await pass(11 * MINUTE)
    expect(heard).toEqual([])
    expect(fetches()).toEqual([])
    stopMessages()
    window.name = ''
  })
})
