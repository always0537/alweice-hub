import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { API_VERSION } from '../src/api'
import { type Person, type Pull, type PullHost, type PullList, resetPulls } from '../src/pulls'
import { resetSession, session } from '../src/session'
import { resetSessions } from '../src/sessions'
import { closeRightPanel, openRightPanel, resetRightPanel } from '../src/workspace/layout'
import { showRight } from '../src/workspace/rightView'
import { useAnyCore } from './any-core'
import {
  answer,
  calls,
  lastSocket,
  later,
  open,
  type Reply,
  settle,
  signIn,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { hello } from './tree-helpers'

useFakeCore()
useAnyCore()

const MINUTE = 60_000
const NOW = Date.UTC(2026, 11, 30, 12)

const person = (name: string, status: Person['status'] = 'waiting', me = false): Person => ({
  name,
  status,
  me,
})
const pull = (number: number, over: Partial<Pull> = {}): Pull => ({
  key: `a:acme/web-app:${number}`,
  host: 'a',
  repo: 'web-app',
  number,
  title: `Title ${number}`,
  author: 'Ann',
  url: `https://a.example.com/acme/web-app/${number}`,
  updatedAt: NOW / 1000 - 5 * 60,
  mine: false,
  head: `head-${number}`,
  merge: 'yes',
  reasons: [],
  said: null,
  build: null,
  canApprove: false,
  methods: ['squash', 'merge', 'rebase'],
  canDeleteBranch: true,
  target: 'master',
  people: [],
  ...over,
})
const host = (id: string, over: Partial<PullHost> = {}): PullHost => ({
  id,
  name: `Host ${id.toUpperCase()}`,
  readAt: NOW / 1000,
  problem: null,
  ...over,
})
const listed = (pulls: Pull[], hosts: PullHost[] = [host('a')]) => ({
  status: 200,
  body: { updating: false, hosts, pulls } satisfies PullList,
})

const LIST = 'GET /api/pulls'
const serve = (pulls: Pull[], hosts?: PullHost[]) => answer(LIST, listed(pulls, hosts))

const find = (test: string) => wrapper.find(`[data-test=${test}]`)
const all = (test: string) => wrapper.findAll(`[data-test=${test}]`)
const text = (test: string) => (find(test).exists() ? find(test).text() : null)
const rowOf = (number: number) => wrapper.get(`[data-pull$=":${number}"]`)
const numbers = () => all('pull').map((r) => Number(r.attributes('data-pull')!.split(':')[2]))
const inRow = (number: number, test: string) => rowOf(number).find(`[data-test=${test}]`)
const textIn = (number: number, test: string) =>
  inRow(number, test).exists() ? inRow(number, test).text() : null
const nameIn = (number: number, test: string) =>
  inRow(number, test).exists() ? inRow(number, test).attributes('aria-label') : null
const icon = () => wrapper.find('[data-test=right-view][data-view=pulls]')
const pressed = () =>
  wrapper.get('[data-test=right-view][aria-pressed=true]').attributes('data-view')
const press = async (el: { trigger: (name: string) => Promise<void> }) => {
  await el.trigger('click')
  await settle()
}
const focused = () => document.activeElement

const sent = (method: string, path: string) =>
  calls.filter((c) => c.method === method && c.path === path)
const reads = () => sent('GET', '/api/pulls').length
const ages = () =>
  sent('POST', '/api/pulls/refresh').map((c) => (JSON.parse(c.body!) as { maxAge: number }).maxAge)

let seq = 0
async function event(type: string, machine = 'local') {
  lastSocket().serverSend({ machine, seq: ++seq, type, session: null, data: {} })
  await settle()
}
const changed = async (pulls: Pull[], hosts?: PullHost[]) => {
  serve(pulls, hosts)
  await event('pulls.changed')
}
async function pass(ms: number) {
  await vi.advanceTimersByTimeAsync(ms)
  await settle()
}

const signedIn = () =>
  answer('GET /api/auth/state', state(true, true, API_VERSION, { lockAfterSecs: 36_000 }))
async function start() {
  signedIn()
  await open('/')
  await hello({})
}
async function showing(pulls: Pull[], hosts?: PullHost[]) {
  serve(pulls, hosts)
  await start()
  showRight('pulls')
  await settle()
}

beforeEach(() => {
  seq = 0
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'],
    now: NOW,
  })
  Object.defineProperty(window, 'innerWidth', { value: 1600, configurable: true })
  resetRightPanel()
})
afterEach(() => {
  closeRightPanel()
  wrapper.unmount()
  vi.restoreAllMocks()
  vi.useRealTimers()
  Object.defineProperty(window, 'innerWidth', { value: 1024, configurable: true })
})

describe('when the view is there', () => {
  it('only with a sign-in', async () => {
    serve([], [])
    await start()
    openRightPanel()
    await settle()
    expect(icon().exists()).toBe(false)
    expect(find('count-badge').exists()).toBe(false)

    await changed([pull(1)])
    expect(icon().exists()).toBe(true)
    await press(icon())
    expect(numbers()).toEqual([1])

    await changed([], [])
    expect(pressed()).toBe('files')
    expect(icon().exists()).toBe(false)
    expect(find('pulls-view').exists()).toBe(false)
    expect(find('right-panel').text()).not.toMatch(/sign in/i)
  })

  it('loading the page again', async () => {
    await showing([pull(1)])
    const loadAgain = async (...replies: Reply[]) => {
      wrapper.unmount()
      resetSession()
      resetSessions()
      resetPulls()
      resetRightPanel()
      answer(LIST, ...replies)
      await start()
    }

    const first = later()
    await loadAgain(first.reply)
    expect(text('right-view-loading')).toBe('Loading…')
    first.give(listed([pull(1)]))
    await settle()
    expect(pressed()).toBe('pulls')
    expect(numbers()).toEqual([1])

    await loadAgain('network-error', listed([pull(2)]))
    expect(text('right-view-loading')).toBe('Loading…')
    await pass(MINUTE)
    expect(pressed()).toBe('pulls')
    expect(numbers()).toEqual([2])

    await loadAgain(listed([], []))
    expect(pressed()).toBe('files')
  })
})

describe('the rows', () => {
  it('the list', async () => {
    const people = [person('zed', 'changes'), person('Bo', 'approved'), person('ann')]
    const tool = (number: number) =>
      pull(number, { key: `b:acme/tool:${number}`, host: 'b', repo: 'tool' })
    await showing([pull(419, { people }), tool(7), pull(3), tool(8)], [host('a'), host('b')])
    expect(numbers()).toEqual([419, 7, 3, 8])
    expect(textIn(419, 'pull-title')).toBe('Title 419')
    expect(textIn(419, 'pull-where')).toBe('web-app #419 · 5m ago')
    expect(textIn(7, 'pull-where')).toBe('tool #7 · 5m ago')
    const marks = rowOf(419).findAll('[data-test=pull-person]')
    expect(marks.map((m) => [m.text(), m.attributes('data-status')])).toEqual([
      ['Z', 'changes'],
      ['B', 'approved'],
      ['A', 'waiting'],
    ])
    expect(marks.map((m) => m.attributes('aria-label'))).toEqual([
      'zed, Changes requested',
      'Bo, Approved',
      'ann, No answer yet',
    ])
  })

  it('long ones', async () => {
    const title = 'A very long title '.repeat(20).trim()
    const people = [
      person('p1', 'changes'),
      person('p2', 'approved'),
      ...[3, 4, 5, 6, 7].map((n) => person(`p${n}`)),
    ]
    await showing([pull(1, { title, people })])
    expect(inRow(1, 'pull-title').classes()).toContain('truncate')
    expect(inRow(1, 'pull-title').attributes('data-tip')).toBe(title)
    const statuses = () =>
      rowOf(1)
        .findAll('[data-test=pull-person]')
        .map((m) => m.attributes('data-status'))
    const more = inRow(1, 'pull-more-people')
    const shown = statuses()
    expect(shown.length).toBeLessThan(7)
    expect(shown.slice(0, 2)).toEqual(['changes', 'approved'])
    expect(more.text()).toBe(`+${7 - shown.length}`)
    expect(more.attributes('aria-label')).toBe(`${7 - shown.length} more reviewers`)
    await press(more)
    expect(statuses()).toHaveLength(7)
    expect(more.attributes('aria-expanded')).toBe('true')
  })

  it('what each row offers', async () => {
    const no = (number: number, over: Partial<Pull>) => pull(number, { merge: 'no', ...over })
    const said = 'The gate is <b>shut</b>'
    const expected: [Pull, string | null, string | null][] = [
      [pull(1), null, 'Merge'],
      [pull(2, { canApprove: true }), null, 'Merge'],
      [no(3, { reasons: ['draft'] }), 'Draft', null],
      [no(4, { reasons: ['noPermission'] }), 'No permission to merge', null],
      [no(5, { reasons: ['conflicts'] }), 'Conflicts', null],
      [no(6, { reasons: ['changesRequested', 'needsApproval'] }), 'Changes requested', null],
      [no(7, { reasons: ['buildFailed'] }), 'Build failed', null],
      [no(8, { reasons: ['buildRunning'] }), 'Build running', null],
      [no(9, { reasons: ['needsApproval'], canApprove: true }), 'Needs approval', 'Approve'],
      [no(10, { reasons: ['openTasks'] }), 'Open tasks', null],
      [no(11, { reasons: ['behind'] }), 'Behind master', null],
      [no(12, { reasons: ['behind'], target: null }), 'Behind the target branch', null],
      [no(13, { reasons: ['other'], said }), said, null],
      [no(14, { reasons: ['other'] }), "Can't merge yet", null],
      [pull(15, { merge: 'checking' }), 'Checking…', null],
      [pull(16, { merge: 'checking', canApprove: true }), 'Checking…', 'Approve'],
    ]
    await showing(expected.map(([p]) => p))
    for (const [{ number }, reason, action] of expected) {
      expect([number, textIn(number, 'pull-reason'), nameIn(number, 'pull-action')]).toEqual([
        number,
        reason,
        action,
      ])
    }
  })

  it('the build', async () => {
    await showing([
      pull(1, { build: 'running' }),
      pull(2, { build: 'failed' }),
      pull(3, { build: 'passed' }),
      pull(4),
    ])
    const names = (test: string) => numbers().map((n) => nameIn(n, test))
    expect(names('pull-action')).toEqual(['Merge', 'Merge', 'Merge', 'Merge'])
    expect(names('pull-build')).toEqual(['Build running', 'Build failed', null, null])
    const drawn = (n: number) => inRow(n, 'pull-build').get('svg').html()
    expect(drawn(1)).not.toBe(drawn(2))

    expect(textIn(2, 'pull-build-text')).toBeNull()
    await press(inRow(2, 'pull-build'))
    expect(textIn(2, 'pull-build-text')).toBe('Build failed')
  })

  it('when there is nothing to show', async () => {
    await showing([], [host('a', { readAt: null }), host('b')])
    expect(text('pulls-message')).toBe('Loading…')
    await changed([], [host('a'), host('b')])
    expect(text('pulls-message')).toBe('No open pull requests')

    const problem = 'It did not answer.'
    const other = pull(2, { key: 'b:acme/tool:2', host: 'b' })
    await changed([pull(1), other], [host('a', { problem }), host('b')])
    expect(text('pulls-problem')).toBe("Can't read Host A: It did not answer.")
    expect(inRow(1, 'pull-action').attributes('aria-disabled')).toBe('true')
    expect(inRow(2, 'pull-action').attributes('aria-disabled')).toBeUndefined()

    await changed([], [host('a', { problem, readAt: null }), host('b')])
    expect(text('pulls-problem')).toBe("Can't read Host A: It did not answer.")
    expect(find('pulls-message').exists()).toBe(false)
  })
})

describe('a row that is open', () => {
  const DETAILS = (number: number) =>
    `/api/pulls/details?key=${encodeURIComponent(`a:acme/web-app:${number}`)}`
  const found = (over = {}) => ({
    status: 200,
    body: { files: 6, added: 120, removed: 34, ...over },
  })
  const asked = (number: number) => sent('GET', DETAILS(number)).length

  it('opening a row', async () => {
    const people = [person('review-bot', 'approved'), person('Bo Long')]
    const full = pull(1, {
      merge: 'no',
      reasons: ['conflicts', 'needsApproval'],
      canApprove: true,
      build: 'failed',
      people,
    })
    await showing([full, pull(2, { url: null }), pull(3, { build: 'passed', people })])
    answer(`GET ${DETAILS(1)}`, found())
    answer(`GET ${DETAILS(2)}`, found({ files: 1, added: null, removed: null }))
    answer(`GET ${DETAILS(3)}`, 'network-error')

    await press(inRow(1, 'pull-action'))
    await press(inRow(1, 'pull-build'))
    expect(find('pull-details').exists()).toBe(false)
    expect(inRow(1, 'pull-title').attributes('aria-expanded')).toBe('false')

    await press(inRow(1, 'pull-where'))
    expect(inRow(1, 'pull-title').attributes('aria-expanded')).toBe('true')
    expect(asked(1)).toBe(1)
    expect(textIn(1, 'pull-author')).toBe('By Ann')
    const reviewers = rowOf(1).findAll('[data-test=pull-reviewer]')
    expect(reviewers[0]!.text()).toMatch(/review-bot\s*Approved$/)
    expect(reviewers[1]!.text()).toMatch(/Bo Long\s*No answer yet$/)
    expect(textIn(1, 'pull-build-result')).toBe('Build failed')
    expect(textIn(1, 'pull-changes')).toMatch(/^6 files\s*\+120\s*−34$/)
    expect(textIn(1, 'pull-host')).toBe('Host A')
    const obstacles = rowOf(1).findAll('[data-test=pull-obstacle]')
    expect(obstacles.map((o) => o.text())).toEqual(['Conflicts', 'Needs approval'])
    const link = inRow(1, 'pull-website')
    expect(link.text()).toBe('Open website')
    expect(link.attributes()).toMatchObject({
      href: full.url,
      target: '_blank',
      rel: 'noopener noreferrer',
    })

    await press(inRow(2, 'pull-title'))
    expect(textIn(2, 'pull-changes')).toBe('1 file')
    expect(inRow(2, 'pull-website').exists()).toBe(false)
    expect(inRow(2, 'pull-build-result').exists()).toBe(false)

    await press(inRow(3, 'pull-title'))
    expect(inRow(3, 'pull-changes').exists()).toBe(false)
    expect(textIn(3, 'pull-author')).toBe('By Ann')
    expect(textIn(3, 'pull-build-result')).toBe('Build passed')

    await changed([pull(3), pull(9), full])
    expect(asked(1)).toBe(1)
    expect(inRow(1, 'pull-details').exists()).toBe(true)
    await press(inRow(1, 'pull-title'))
    expect(inRow(1, 'pull-details').exists()).toBe(false)
  })

  it('new commits change what is in it', async () => {
    await showing([pull(1)])
    answer(`GET ${DETAILS(1)}`, found(), found({ files: 7 }))
    await press(inRow(1, 'pull-title'))
    await changed([pull(1, { head: 'newer' })])
    expect(textIn(1, 'pull-changes')).toMatch(/^7 files/)
  })
})

describe('the count', () => {
  it('how many can be dealt with', async () => {
    const waits = { merge: 'no', reasons: ['needsApproval'] } as const
    const only = pull(3, { ...waits, reasons: ['conflicts'] })
    const unreadable = pull(4, { key: 'b:acme/tool:4', host: 'b' })
    const hosts = [host('a'), host('b', { problem: 'It did not answer.' })]
    const toApprove = pull(2, { ...waits, reasons: ['needsApproval'], canApprove: true })
    serve([pull(1), toApprove, only, unreadable], hosts)
    await start()
    for (const test of ['files-button', 'narrow-files']) {
      expect(find(test).get('[data-test=count-badge]').text()).toBe('2')
      expect(find(test).attributes('aria-label')).toBe(
        'Side panel, 2 pull requests you can deal with',
      )
    }
    openRightPanel()
    await settle()
    expect(icon().get('[data-test=count-badge]').text()).toBe('2')

    await changed([pull(1), only], hosts)
    expect(icon().attributes('aria-label')).toBe('Pull requests, 1 pull request you can deal with')
    await changed([only, unreadable], hosts)
    expect(find('count-badge').exists()).toBe(false)
    expect(icon().attributes('aria-label')).toBe('Pull requests')
  })
})

describe('staying up to date', () => {
  it('keeps up', async () => {
    serve([pull(1)])
    answer('GET /api/auth/state', state(true, false))
    await open('/')
    expect(reads()).toBe(0)
    signedIn()
    answer('POST /api/auth/login', { status: 204 })
    await signIn('secret')
    await hello({})
    expect(reads()).toBe(1)
    expect(ages()).toEqual([240])
    await pass(5 * MINUTE)
    expect(ages()).toEqual([240, 240])

    showRight('pulls')
    await settle()
    expect(ages().slice(2)).toEqual([45])
    await pass(MINUTE)
    expect(ages().slice(3)).toEqual([45])
    showRight('git')
    await settle()
    expect(ages().slice(4)).toEqual([240])
    showRight('pulls')
    await settle()
    await press(find('pulls-refresh'))
    expect(ages().slice(5)).toEqual([45, 0])
    expect(reads()).toBe(1)

    await event('pulls.changed', 'm1')
    expect(reads()).toBe(1)
    await changed([pull(1), pull(2)])
    expect(reads()).toBe(2)
    expect(numbers()).toEqual([1, 2])
    await event('resync')
    expect(reads()).toBe(3)
  })

  it('an older answer does not replace a newer one', async () => {
    await showing([pull(1)])
    const slow = later()
    answer(LIST, slow.reply, listed([pull(3)]))
    await event('pulls.changed')
    await event('pulls.changed')
    expect(numbers()).toEqual([3])
    slow.give(listed([pull(2)]))
    await settle()
    expect(numbers()).toEqual([3])
  })

  const ROW = 60
  function layOut() {
    const box = find('pulls-list').element
    const rect = (top: number, height: number) => new DOMRect(0, top, 280, height)
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: Element,
    ) {
      if (!this.matches('[data-pull]')) return rect(100, 200)
      const at = [...this.parentElement!.children].indexOf(this)
      return rect(100 + at * ROW - box.scrollTop, ROW)
    })
    return box
  }

  it('an update keeps the place', async () => {
    const builds = (...list: number[]) => list.map((n) => pull(n, { build: 'failed' }))
    await showing(builds(1, 2, 3, 4, 5, 6))
    const box = layOut()
    const elements = new Map(numbers().map((n) => [n, rowOf(n).element]))
    box.scrollTop = 2 * ROW + 10
    const top = () => rowOf(3).element.getBoundingClientRect().top
    const before = top()
    const button = inRow(4, 'pull-build').element as HTMLElement
    button.focus()

    await changed(builds(4, 7, 1, 3, 6, 5))
    expect(numbers()).toEqual([4, 7, 1, 3, 6, 5])
    for (const n of [1, 3, 4, 5, 6]) expect(rowOf(n).element).toBe(elements.get(n))
    expect(top()).toBe(before)
    expect(focused()).toBe(button)

    await changed(builds(5, 6, 7, 8, 4))
    expect(focused()).toBe(button)
    expect(session.phase).toBe('ready')
  })
})
