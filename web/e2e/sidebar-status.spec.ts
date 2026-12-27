import { execFileSync } from 'node:child_process'
import { mkdirSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { expect, type BrowserContext, type Page } from '@playwright/test'
import {
  addAgent,
  endShown,
  home,
  removeAgents,
  rowsOf,
  sidebarOf,
  signIn,
  startConversation,
  test,
  work,
  writeScript,
} from './helpers'

// The statuses on the sidebar's cards (Needs you, Failed, Done and the rest), grouping by status,
// the sort, and pinning, against the core's script driver (see helpers.ts). Each test leaves
// without its agents (so without their conversations), with the script empty and its folders
// deleted.
const AGENT = 'e2e status'
// The agent of the "can't be used" checks, in a config folder of its own: the shared ones stay
// as they are.
const PIN_AGENT = 'e2e status pin'
const pinHome = join(home, '.claude-e2e-pin')
// Where the conversations run, inside the shared working folder.
const root = join(work, 'status-e2e')
// Changes of status within 2 seconds (PRD decision 27).
const soon = expect.configure({ timeout: 2000 })

const delay = (delayMs: number) => ({ delayMs })
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const done = { type: 'turn_ended', data: { reason: 'done' } }
const failedTurn = { type: 'turn_ended', data: { reason: 'error', message: 'boom' } }
const crash = { type: 'exited', data: { reason: 'exit code 1: boom' } }
const permission = (requestId: string, title: string) => ({
  type: 'request',
  data: {
    requestId,
    kind: 'permission',
    title,
    body: null,
    options: [
      { id: 'allow', label: 'Allow' },
      { id: 'deny', label: 'Deny' },
    ],
  },
})

// What the agent does, picked by a word of what is said. A turn that ends while the conversation
// is not open waits 3 seconds first: time to leave it.
const live = {
  prompts: [
    { match: 'ask', steps: [permission('r1', 'May I?')] },
    { match: 'fail', steps: [delay(3000), failedTurn] },
    { match: 'crash', steps: [delay(3000), crash] },
    { match: 'later', steps: [delay(3000), done] },
    { match: 'slow', steps: [delay(8000), done] },
    { match: 'long', steps: [delay(60_000), done] },
    { steps: [text('m1', 'OK.'), done] },
  ],
  answers: [{ steps: [done] }],
}

const contexts: BrowserContext[] = []

test.beforeEach(() => {
  mkdirSync(root, { recursive: true })
})

test.afterEach(async () => {
  writeScript({})
  for (const c of contexts.splice(0)) await c.close()
  await removeAgents((name) => name === AGENT || name === PIN_AGENT)
  rmSync(root, { recursive: true, force: true, maxRetries: 5 })
  for (const folder of [pinHome, `${pinHome}-gone`]) {
    rmSync(folder, { recursive: true, force: true, maxRetries: 5 })
  }
})

/** The card of the conversation at `url` (`/sessions/<id>`). */
const cardAt = (page: Page, url: string) => rowsOf(page).and(page.locator(`[href="${url}"]`))

/** A new signed-in window, closed after the test. */
async function otherWindow(browser: import('@playwright/test').Browser) {
  const context = await browser.newContext()
  contexts.push(context)
  const page = await context.newPage()
  await signIn(page)
  return page
}

/**
 * Waits until the core has the result of the conversation at `url` as seen (no `attention`). A
 * result seen while open shows at once, but the core hears of it a moment later: leaving the page
 * (`goto`, `reload`) before then would show it as Done or Failed again.
 */
async function seenByCore(page: Page, url: string) {
  const id = decodeURIComponent(url.slice('/sessions/'.length))
  await expect
    .poll(async () => {
      const res = await page.request.get('/api/sessions')
      const { sessions } = (await res.json()) as {
        sessions: { id: string; attention: string | null }[]
      }
      return sessions.find((s) => s.id === id)?.attention
    })
    .toBeNull()
}

/**
 * Waits until the core runs no turn in the conversation at `url`. Asked once the core has taken
 * a message (its turn runs from then on), it means that turn has ended there, its result
 * included. Only a wait: the test's time limit ends it.
 */
async function turnEndedAtCore(page: Page, url: string) {
  const id = decodeURIComponent(url.slice('/sessions/'.length))
  for (;;) {
    const res = await page.request.get('/api/sessions')
    const { sessions } = (await res.json()) as {
      sessions: { id: string; turnRunning: boolean }[]
    }
    if (sessions.find((s) => s.id === id)?.turnRunning === false) return
    await page.waitForTimeout(100)
  }
}

/**
 * Starts a conversation in `folder` saying `words`, and waits until its card is on the list with
 * the status `status` (`idle`: its turn ended while open, and the core has that seen); returns its
 * address. A new conversation's card is idle until its first turn starts: the card is looked at
 * only once the core has taken the message (it answers once the turn runs) and, for `idle`, once
 * that turn has ended there. Else `idle` could be the one before the turn, and the turn would end
 * after the test left the conversation: Done.
 */
async function start(page: Page, folder: string, words: string, status: string) {
  const sent = page.waitForResponse(
    (r) =>
      r.request().method() === 'POST' &&
      /^\/api\/sessions\/[^/]+\/prompts$/.test(new URL(r.url()).pathname),
  )
  await startConversation(page, folder, words)
  await sent
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  const url = new URL(page.url()).pathname
  if (status === 'idle') await turnEndedAtCore(page, url)
  await expect(cardAt(page, url)).toHaveAttribute('data-status', status)
  if (status === 'idle') await seenByCore(page, url)
  return url
}

async function say(page: Page, words: string) {
  await page.getByTestId('chat-input').fill(words)
  await page.getByTestId('chat-input').press('Enter')
}

/**
 * Records every status the card at `url` takes from now on (Playwright only sees the last one):
 * `statusesOf` answers them, the current one first.
 */
async function recordStatuses(page: Page, url: string) {
  await cardAt(page, url).evaluate((card) => {
    const seen = [card.getAttribute('data-status') ?? '']
    ;(window as unknown as { statuses: string[] }).statuses = seen
    new MutationObserver(() => seen.push(card.getAttribute('data-status') ?? '')).observe(card, {
      attributes: true,
      attributeFilter: ['data-status'],
    })
  })
}
const statusesOf = (page: Page) =>
  page.evaluate(() => (window as unknown as { statuses: string[] }).statuses)

/**
 * Puts the tab in the background or in front. Playwright has no way to, so the page's
 * `document.visibilityState` is overridden and the event the app listens to is sent.
 */
async function setVisibility(page: Page, state: 'hidden' | 'visible') {
  await page.evaluate((value) => {
    Object.defineProperty(document, 'visibilityState', { value, configurable: true })
    document.dispatchEvent(new Event('visibilitychange'))
  }, state)
}

test('statuses on the cards', async ({ page, browser }) => {
  test.setTimeout(180_000)
  writeScript({ live })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)

  // 9. Needs you: still there once looked at, gone once answered.
  const ask = await start(page, root, 'ask me', 'waiting')
  await expect(cardAt(page, ask).getByRole('img', { name: 'Needs you' })).toBeVisible()
  await page.goto('/')
  await cardAt(page, ask).click()
  const request = page.getByTestId('request')
  await expect(request).toBeVisible()
  await page.waitForTimeout(1000)
  await expect(cardAt(page, ask)).toHaveAttribute('data-status', 'waiting')
  await request.getByRole('button', { name: 'Allow' }).click()
  await soon(cardAt(page, ask)).not.toHaveAttribute('data-status', 'waiting')
  // Its turn ended while open: seen.
  await seenByCore(page, ask)

  // 10. Failed: a turn that ends in an error while the conversation is not open; seen, it is
  // idle.
  const fail = await start(page, root, 'fail now', 'working')
  await page.goto('/')
  await expect(cardAt(page, fail)).toHaveAttribute('data-status', 'failed', { timeout: 5000 })
  await expect(cardAt(page, fail).getByRole('img', { name: 'Failed' })).toBeVisible()
  await cardAt(page, fail).click()
  await soon(cardAt(page, fail)).toHaveAttribute('data-status', 'idle')
  await seenByCore(page, fail)
  // The CLI ending with an error on its own: failed too; seen, it is ended.
  const crashed = await start(page, root, 'crash now', 'working')
  await page.goto('/')
  await expect(cardAt(page, crashed)).toHaveAttribute('data-status', 'failed', { timeout: 5000 })
  await cardAt(page, crashed).click()
  await soon(cardAt(page, crashed)).toHaveAttribute('data-status', 'ended')
  await seenByCore(page, crashed)

  // 11. Done: a turn that ends while the tab is in the background; seen once it is in front.
  const later = await start(page, root, 'later please', 'working')
  await setVisibility(page, 'hidden')
  await expect(cardAt(page, later)).toHaveAttribute('data-status', 'done', { timeout: 5000 })
  await expect(cardAt(page, later).getByRole('img', { name: 'Done' })).toBeVisible()
  await setVisibility(page, 'visible')
  await soon(cardAt(page, later)).toHaveAttribute('data-status', 'idle')
  // Open, in front: never done.
  await recordStatuses(page, later)
  await say(page, 'later again')
  await expect(cardAt(page, later)).toHaveAttribute('data-status', 'working')
  await expect(cardAt(page, later)).toHaveAttribute('data-status', 'idle', { timeout: 5000 })
  expect(await statusesOf(page)).toContain('working')
  expect(await statusesOf(page)).not.toContain('done')
  await seenByCore(page, later)

  // 12. Stopped while not open: idle, never done or failed. Stopped through the API: the stop
  // button is in the conversation, and an open conversation shows no Done anyway.
  const long = await start(page, root, 'long one', 'working')
  await page.goto('/')
  await recordStatuses(page, long)
  const stopped = await page.request.post(`/api${long}/interrupt`, {
    data: {},
    headers: { 'Content-Type': 'application/json' },
  })
  expect(stopped.ok()).toBe(true)
  await soon(cardAt(page, long)).toHaveAttribute('data-status', 'idle')
  await page.waitForTimeout(1000)
  expect(await statusesOf(page)).not.toContain('done')
  expect(await statusesOf(page)).not.toContain('failed')

  // 13. Seen in another browser: gone in this one too, without reloading.
  const b = await otherWindow(browser)
  const both = await start(page, root, 'later for both', 'working')
  await page.goto('/')
  await expect(cardAt(b, both)).toHaveAttribute('data-status', 'done', { timeout: 5000 })
  await expect(cardAt(page, both)).toHaveAttribute('data-status', 'done')
  await cardAt(page, both).click()
  await soon(cardAt(b, both)).not.toHaveAttribute('data-status', 'done')
  await seenByCore(page, both)

  // 14. An agent that can't be used (not signed in, its config folder gone, its CLI not found) is
  // not an error. Its own agent, the only one then, so New conversation picks it.
  await removeAgents((name) => name === AGENT)
  mkdirSync(pinHome, { recursive: true })
  writeFileSync(join(pinHome, '.credentials.json'), '{}')
  await page.goto('/')
  await addAgent(page, '~/.claude-e2e-pin', PIN_AGENT)
  const idle = await start(page, root, 'hello', 'idle')
  await page.goto('/')
  /** What the core says of the agent now. */
  const agentStatus = async () => {
    const res = await page.request.get('/api/agents')
    const { agents } = (await res.json()) as { agents: { name: string; status: string }[] }
    return agents.find((a) => a.name === PIN_AGENT)?.status
  }
  /** Once the core sees the agent as `status`, the card stays idle for 3 seconds, reload too. */
  const staysIdle = async (status: string) => {
    await expect.poll(agentStatus).toBe(status)
    await page.waitForTimeout(3000)
    await expect(cardAt(page, idle)).toHaveAttribute('data-status', 'idle')
    await page.reload()
    await expect(cardAt(page, idle)).toHaveAttribute('data-status', 'idle')
  }
  expect(await agentStatus()).toBe('ok')
  rmSync(join(pinHome, '.credentials.json'))
  await staysIdle('not_signed_in')
  // Signed in again only once it is moved: Windows moves no folder with a file open in it, and the
  // core opens this one each time it looks whether the agent is signed in.
  renameSync(pinHome, `${pinHome}-gone`)
  writeFileSync(join(`${pinHome}-gone`, '.credentials.json'), '{}')
  try {
    await staysIdle('dir_missing')
  } finally {
    renameSync(`${pinHome}-gone`, pinHome)
  }
  // Last: the fake CLI is every agent's, so it is put back before anything else.
  const cli = join(dirname(home), 'bin', process.platform === 'win32' ? 'claude.cmd' : 'claude')
  renameSync(cli, `${cli}.gone`)
  try {
    await staysIdle('cli_not_found')
  } finally {
    renameSync(`${cli}.gone`, cli)
  }
  await expect.poll(agentStatus).toBe('ok')
})

// Git information arrives within 5 seconds of a repo being made.
const gitSoon = expect.configure({ timeout: 5000 })

function git(cwd: string, ...args: string[]) {
  execFileSync('git', ['-c', 'user.name=test', '-c', 'user.email=test@example.invalid', ...args], {
    cwd,
    stdio: 'ignore',
  })
}

/** A new repo `app` under the test's folder, on `main`, with one empty commit; its path. */
function makeApp() {
  const app = join(root, 'app')
  mkdirSync(app, { recursive: true })
  git(app, 'init', '-b', 'main')
  git(app, 'commit', '--allow-empty', '-m', 'init')
  return app
}

/** Picks a choice of the view options (`group-by-status`, `sort-by-lastSent`, …). */
async function viewOption(page: Page, choice: string) {
  await sidebarOf(page).getByTestId('view-options').click()
  const menu = page.getByTestId('view-menu')
  await expect(menu).toBeVisible()
  await menu.getByTestId(choice).click()
  await expect(menu).toBeHidden()
}

/** The view preferences this browser keeps. */
const savedView = (page: Page) =>
  page.evaluate(() => JSON.parse(localStorage.getItem('alweice-hub-sidebar-view') ?? '{}'))

/** The addresses of the cards, top to bottom (of `within`, or the whole sidebar). */
const urlsOf = (page: Page, within = sidebarOf(page)) =>
  within.getByTestId('session').evaluateAll((cards) => cards.map((c) => c.getAttribute('href')))

const statusGroupOf = (page: Page, status: string) =>
  sidebarOf(page).locator(`[data-test=status-group][data-status=${status}]`)
const pinnedOf = (page: Page) => sidebarOf(page).getByTestId('pinned')
/** The pin button of the card at `url`. */
const pinOf = (page: Page, url: string) =>
  sidebarOf(page)
    .locator('li', { has: page.locator(`[href="${url}"]`) })
    .getByTestId('pin-session')

test('modes and sorting: grouped by status, kept per browser', async ({ page, browser }) => {
  test.setTimeout(180_000)
  writeScript({ live })
  const app = makeApp()
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)

  // 15. Grouped by status: one group per status there is, in a fixed order.
  const idle = await start(page, app, 'hello', 'idle')
  const ask = await start(page, app, 'ask me', 'waiting')
  const fail = await start(page, app, 'fail now', 'working')
  await page.goto('/')
  const later = await start(page, app, 'later please', 'working')
  await page.goto('/')
  const long = await start(page, app, 'long one', 'working')
  await page.goto('/')
  await expect(cardAt(page, fail)).toHaveAttribute('data-status', 'failed', { timeout: 5000 })
  await expect(cardAt(page, later)).toHaveAttribute('data-status', 'done', { timeout: 5000 })
  await viewOption(page, 'group-by-status')
  await expect(sidebarOf(page).getByTestId('project')).toHaveCount(0)
  await expect(sidebarOf(page).getByTestId('status-group-label')).toHaveText([
    'Needs you',
    'Failed',
    'Done',
    'Working',
    'Idle',
  ])
  for (const [status, url] of [
    ['waiting', ask],
    ['failed', fail],
    ['done', later],
    ['working', long],
    ['idle', idle],
  ] as const) {
    await expect.poll(() => urlsOf(page, statusGroupOf(page, status))).toEqual([url])
  }
  // Out of their project, the cards say where they are.
  await gitSoon(cardAt(page, idle).getByTestId('session-where')).toHaveText('app · main')
  await expect(cardAt(page, idle).getByTestId('session-agent')).toHaveCount(0)
  // Grouped by project again: the agent's name.
  await viewOption(page, 'group-by-project')
  await expect(sidebarOf(page).getByTestId('status-group')).toHaveCount(0)
  await expect(cardAt(page, idle).getByTestId('session-agent')).toHaveText(AGENT)
  await expect(cardAt(page, idle).getByTestId('session-where')).toHaveCount(0)

  // 16. Kept in this browser, over a reload; another browser has the defaults.
  await viewOption(page, 'group-by-status')
  await viewOption(page, 'sort-by-lastSent')
  await page.reload()
  await expect(sidebarOf(page).getByTestId('status-group')).toHaveCount(5)
  expect(await savedView(page)).toMatchObject({ groupBy: 'status', sortBy: 'lastSent' })
  await sidebarOf(page).getByTestId('view-options').click()
  for (const [choice, checked] of [
    ['group-by-project', 'false'],
    ['group-by-status', 'true'],
    ['sort-by-added', 'false'],
    ['sort-by-lastSent', 'true'],
  ]) {
    await expect(page.getByTestId(choice!)).toHaveAttribute('aria-checked', checked!)
  }
  await page.keyboard.press('Escape')
  const b = await otherWindow(browser)
  await expect(sidebarOf(b).getByTestId('project')).toHaveCount(1)
  await expect(sidebarOf(b).getByTestId('status-group')).toHaveCount(0)
  await sidebarOf(b).getByTestId('view-options').click()
  await expect(b.getByTestId('group-by-project')).toHaveAttribute('aria-checked', 'true')
  await expect(b.getByTestId('sort-by-added')).toHaveAttribute('aria-checked', 'true')
})

test('modes and sorting: by added and by last sent', async ({ page }) => {
  test.setTimeout(180_000)
  writeScript({ live })
  const app = makeApp()
  const notes = join(root, 'notes')
  mkdirSync(notes)
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const a1 = await start(page, app, 'hello a1', 'idle')
  const a2 = await start(page, app, 'hello a2', 'idle')
  const n1 = await start(page, notes, 'hello n1', 'idle')
  const n2 = await start(page, notes, 'hello n2', 'idle')
  await page.goto('/')
  const projectNames = sidebarOf(page).getByTestId('project-name')
  await gitSoon(projectNames).toHaveText(['notes', 'app · main'])

  // 17. By when added: a turn run, ended and looked at moves nothing.
  const added = [n2, n1, a2, a1]
  await expect.poll(() => urlsOf(page)).toEqual(added)
  await cardAt(page, a1).click()
  // The time of the last send counts in seconds: this one comes in a later second than the
  // first messages, so that it is the last sent below.
  await page.waitForTimeout(1100)
  await say(page, 'later please')
  await expect(cardAt(page, a1)).toHaveAttribute('data-status', 'working')
  await expect.poll(() => urlsOf(page)).toEqual(added)
  await expect(cardAt(page, a1)).toHaveAttribute('data-status', 'idle', { timeout: 5000 })
  await seenByCore(page, a1)
  await page.goto('/')
  await cardAt(page, a1).click()
  await expect(cardAt(page, a1)).toHaveAttribute('aria-current', 'page')
  await expect.poll(() => urlsOf(page)).toEqual(added)
  await expect(projectNames).toHaveText(['notes', 'app · main'])

  // 18. By last sent: sending in the lowest card of the lower project brings both to the top;
  // the agent's turn ending moves nothing.
  // a1 was sent to last: its project is on top now.
  await viewOption(page, 'sort-by-lastSent')
  await expect.poll(() => urlsOf(page)).toEqual([a1, a2, n2, n1])
  await expect(projectNames).toHaveText(['app · main', 'notes'])
  await cardAt(page, n1).click()
  await say(page, 'later again')
  await soon(projectNames).toHaveText(['notes', 'app · main'])
  await expect.poll(() => urlsOf(page), { timeout: 2000 }).toEqual([n1, n2, a1, a2])
  await expect(cardAt(page, n1)).toHaveAttribute('data-status', 'working')
  await expect(cardAt(page, n1)).toHaveAttribute('data-status', 'idle', { timeout: 5000 })
  await expect.poll(() => urlsOf(page)).toEqual([n1, n2, a1, a2])
  await expect(projectNames).toHaveText(['notes', 'app · main'])
})

test('modes and sorting: grouped by status, by when added', async ({ page }) => {
  test.setTimeout(120_000)
  writeScript({ live })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await viewOption(page, 'group-by-status')
  const c1 = await start(page, root, 'hello c1', 'idle')
  const c2 = await start(page, root, 'slow c2', 'working')
  const c3 = await start(page, root, 'hello c3', 'idle')
  const idleGroup = statusGroupOf(page, 'idle')
  await expect.poll(() => urlsOf(page, idleGroup)).toEqual([c3, c1])
  await expect.poll(() => urlsOf(page, statusGroupOf(page, 'working'))).toEqual([c2])

  // 23. Looked at while it works, c2 ends idle: it changes group, and goes between c3 and c1 as
  // added; their order stays.
  await cardAt(page, c2).click()
  await expect(cardAt(page, c2)).toHaveAttribute('aria-current', 'page')
  await expect(statusGroupOf(page, 'working')).toHaveCount(0, { timeout: 10_000 })
  await expect.poll(() => urlsOf(page, idleGroup), { timeout: 2000 }).toEqual([c3, c2, c1])
})

test('pins', async ({ page, browser }) => {
  test.setTimeout(180_000)
  writeScript({ live })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const p1 = await start(page, root, 'hello p1', 'idle')
  const p2 = await start(page, root, 'hello p2', 'idle')
  const ask = await start(page, root, 'ask me', 'waiting')
  await page.goto('/')
  const b = await otherWindow(browser)
  await expect(rowsOf(b)).toHaveCount(3)
  await expect(pinnedOf(page)).toHaveCount(0)

  // 19. Pinned: on top, out of its group, saying where it is.
  const pin2 = pinOf(page, p2)
  await expect(pin2).toHaveAttribute('aria-label', 'Pin')
  await page.mouse.move(900, 5)
  await expect(pin2).toHaveCSS('opacity', '0')
  await cardAt(page, p2).hover()
  await expect(pin2).toHaveCSS('opacity', '1')
  await pin2.click()
  await soon(pinnedOf(page)).toBeVisible()
  await expect(pinnedOf(page).getByTestId('pinned-label')).toHaveText('Pinned')
  await expect.poll(() => urlsOf(page, pinnedOf(page))).toEqual([p2])
  await expect.poll(() => urlsOf(page, sidebarOf(page).getByTestId('project'))).toEqual([ask, p1])
  await expect(cardAt(page, p2).getByTestId('session-where')).toHaveText('status-e2e')
  // The pinned section comes first.
  await expect.poll(() => urlsOf(page)).toEqual([p2, ask, p1])
  // Another browser follows without reloading.
  await expect.poll(() => urlsOf(b, pinnedOf(b)), { timeout: 2000 }).toEqual([p2])
  // Grouped by status too.
  await viewOption(page, 'group-by-status')
  await expect.poll(() => urlsOf(page)).toEqual([p2, ask, p1])
  await expect.poll(() => urlsOf(page, statusGroupOf(page, 'idle'))).toEqual([p1])
  // The newest pin first, also above a conversation added later. Pins count in seconds: this
  // one comes in a later second.
  await page.waitForTimeout(1100)
  await pinOf(page, p1).click()
  await expect.poll(() => urlsOf(page, pinnedOf(page)), { timeout: 2000 }).toEqual([p1, p2])
  await expect(statusGroupOf(page, 'idle')).toHaveCount(0)
  await expect.poll(() => urlsOf(b, pinnedOf(b)), { timeout: 2000 }).toEqual([p1, p2])
  await page.waitForTimeout(1100)
  await pinOf(page, ask).click()
  await expect.poll(() => urlsOf(page, pinnedOf(page)), { timeout: 2000 }).toEqual([ask, p1, p2])
  await expect(statusGroupOf(page, 'waiting')).toHaveCount(0)

  // 20. Kept over a reload, and in another browser.
  await page.reload()
  await expect(pinnedOf(page)).toBeVisible()
  await expect.poll(() => urlsOf(page, pinnedOf(page))).toEqual([ask, p1, p2])
  await b.reload()
  await expect(pinnedOf(b)).toBeVisible()
  await expect.poll(() => urlsOf(b, pinnedOf(b))).toEqual([ask, p1, p2])

  // A pinned card always shows its filled pin, Unpin, without hovering.
  await page.mouse.move(900, 5)
  const unpin1 = pinOf(page, p1)
  await expect(unpin1).toHaveAttribute('aria-label', 'Unpin')
  await expect(unpin1).toHaveAttribute('data-tip', 'Unpin')
  await expect(unpin1).toHaveCSS('opacity', '1')
  await expect(unpin1).toBeVisible()
  // Unpinned in one browser: back in its group, in the other one too.
  await unpin1.click()
  await expect.poll(() => urlsOf(page, pinnedOf(page)), { timeout: 2000 }).toEqual([ask, p2])
  await expect.poll(() => urlsOf(page, statusGroupOf(page, 'idle'))).toEqual([p1])
  await expect(cardAt(page, p1).getByTestId('session-where')).toHaveText('status-e2e')
  await expect.poll(() => urlsOf(b, pinnedOf(b)), { timeout: 2000 }).toEqual([ask, p2])
  await expect.poll(() => urlsOf(b, sidebarOf(b).getByTestId('project'))).toEqual([p1])
  await pinOf(b, ask).click()
  await expect.poll(() => urlsOf(page, pinnedOf(page)), { timeout: 2000 }).toEqual([p2])
  await expect.poll(() => urlsOf(b, pinnedOf(b))).toEqual([p2])
})

test('status groups collapse', async ({ page }) => {
  test.setTimeout(120_000)
  writeScript({ live })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const idle = await start(page, root, 'hello', 'idle')
  await start(page, root, 'ask me', 'waiting')
  const ask2 = await start(page, root, 'ask again', 'waiting')
  await page.goto('/')
  await viewOption(page, 'group-by-status')
  await pinOf(page, ask2).click()
  await expect(pinnedOf(page)).toBeVisible()

  // 21. Collapsed: how many, and for the pinned section the status that most needs you; kept
  // over a reload.
  const pinnedToggle = pinnedOf(page).getByTestId('pinned-toggle')
  const waiting = statusGroupOf(page, 'waiting')
  const waitingToggle = waiting.getByTestId('status-group-toggle')
  const idleToggle = statusGroupOf(page, 'idle').getByTestId('status-group-toggle')
  for (const toggle of [pinnedToggle, waitingToggle, idleToggle]) await toggle.click()
  await expect(rowsOf(page)).toHaveCount(0)
  await expect(pinnedOf(page).getByTestId('group-count')).toHaveText('1')
  await expect(pinnedOf(page).getByTestId('group-worst')).toHaveAttribute('aria-label', 'Needs you')
  await expect(waiting.getByTestId('group-count')).toHaveText('1')
  await expect(waiting.getByTestId('group-worst')).toHaveCount(0)
  await expect(statusGroupOf(page, 'idle').getByTestId('group-count')).toHaveText('1')
  await page.reload()
  for (const toggle of [pinnedToggle, waitingToggle, idleToggle]) {
    await expect(toggle).toHaveAttribute('aria-expanded', 'false')
  }
  await expect(rowsOf(page)).toHaveCount(0)

  // An address in a collapsed group opens it.
  await page.goto(idle)
  await expect(idleToggle).toHaveAttribute('aria-expanded', 'true')
  await expect(cardAt(page, idle)).toHaveAttribute('aria-current', 'page')
  await expect(pinnedToggle).toHaveAttribute('aria-expanded', 'false')
})

// Background work (PRD-19): the script sends what runs in the background and replies that come
// outside a turn; no real agent is needed.
const item = (id: string, kind: string, description: string) => ({
  id,
  kind,
  description,
  startedAt: 1796973435030,
})
const sub = (id: string) => item(id, 'subagent', 'wait')
const shell = (id: string) => item(id, 'shell', 'sleep 30')
const sched = (id: string) => ({ id, kind: 'scheduled', description: 'reply tick', startedAt: null })
const background = (...items: object[]) => ({ type: 'background', data: { items } })
const replyArrived = { type: 'reply_arrived', data: {} }
// None of the words is part of another.
const bgLive = {
  prompts: [
    { match: 'three subs', steps: [background(sub('a1'), sub('a2'), sub('a3')), done] },
    { match: 'two subs', steps: [background(sub('a1'), sub('a2')), done] },
    {
      match: 'mixed work',
      steps: [background(sub('a1'), sub('a2'), shell('b1'), sched('c1')), done],
    },
    { match: 'all done', steps: [background(), done] },
    { match: 'one sub', steps: [background(sub('a1')), done] },
    { match: 'sub while busy', steps: [background(sub('a1')), delay(3000), done] },
    {
      match: 'tick later',
      steps: [background(sched('c1')), done, delay(4000), text('m2', 'tick'), replyArrived],
    },
    { match: 'timer', steps: [background(sched('c1')), delay(60_000), done] },
    { steps: [text('m1', 'OK.'), done] },
  ],
}
/** The background count on the card of the conversation at `url`. */
const countOf = (page: Page, url: string) => cardAt(page, url).getByTestId('background-count')
const heightOf = async (page: Page, url: string) => (await cardAt(page, url).boundingBox())!.height

test('background work on the cards', async ({ page, browser }) => {
  test.setTimeout(120_000)
  writeScript({ live: bgLive })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)

  // A turn ends with three subagents running: background, with their count; not running, so
  // the conversation offers Send, not Stop.
  const url = await start(page, root, 'three subs', 'background')
  await expect(cardAt(page, url).getByRole('img', { name: 'Background tasks running' })).toBeVisible()
  await expect(countOf(page, url)).toHaveText('3')
  await expect(countOf(page, url)).toHaveAttribute('data-tip', '3 subagents')
  await expect(countOf(page, url)).toHaveAttribute('aria-label', '3 subagents')
  await expect(page.getByTestId('send')).toBeVisible()
  await expect(page.getByTestId('stop')).toHaveCount(0)
  const withCount = await heightOf(page, url)

  // In another browser too, and both follow a change within 2 seconds.
  const b = await otherWindow(browser)
  await soon(countOf(b, url)).toHaveText('3')
  await say(page, 'two subs')
  for (const p of [page, b]) {
    await soon(countOf(p, url)).toHaveText('2')
    await soon(countOf(p, url)).toHaveAttribute('data-tip', '2 subagents')
  }
  await seenByCore(page, url)
  await page.reload()
  await expect(cardAt(page, url)).toHaveAttribute('data-status', 'background')
  await expect(countOf(page, url)).toHaveText('2')

  // Each kind counted.
  await say(page, 'mixed work')
  await soon(countOf(page, url)).toHaveText('4')
  await soon(countOf(page, url)).toHaveAttribute('data-tip', '2 subagents · 1 shell · 1 scheduled')

  // None left: no count (not 0), idle, and the card as high as with one.
  await say(page, 'all done')
  await soon(countOf(page, url)).toHaveCount(0)
  await soon(cardAt(page, url)).toHaveAttribute('data-status', 'idle')
  expect(Math.abs(withCount - (await heightOf(page, url)))).toBeLessThanOrEqual(0.5)

  // Ended: no count, also after a reload.
  await say(page, 'one sub')
  await soon(countOf(page, url)).toHaveText('1')
  await endShown(page)
  await expect(cardAt(page, url)).toHaveAttribute('data-status', 'ended')
  await expect(countOf(page, url)).toHaveCount(0)
  await seenByCore(page, url)
  await page.reload()
  await expect(cardAt(page, url)).toHaveAttribute('data-status', 'ended')
  await expect(countOf(page, url)).toHaveCount(0)
})

test('a result to see while background work runs', async ({ page }) => {
  test.setTimeout(120_000)
  writeScript({ live: bgLive })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)

  // Counted while a turn runs too; the turn ends while not open: Done, the count kept; seen,
  // background.
  const busy = await start(page, root, 'sub while busy', 'working')
  await expect(countOf(page, busy)).toHaveText('1')
  await expect(countOf(page, busy)).toHaveAttribute('data-tip', '1 subagent')
  await page.goto('/')
  await expect(cardAt(page, busy)).toHaveAttribute('data-status', 'done', { timeout: 5000 })
  await expect(countOf(page, busy)).toHaveText('1')
  await cardAt(page, busy).click()
  await soon(cardAt(page, busy)).toHaveAttribute('data-status', 'background')
  await seenByCore(page, busy)

  // A reply that comes outside a turn while not open: Done, the count kept; seen, background.
  await say(page, 'tick later')
  await expect(cardAt(page, busy)).toHaveAttribute('data-status', 'background')
  await expect(countOf(page, busy)).toHaveText('1')
  await expect(countOf(page, busy)).toHaveAttribute('data-tip', '1 scheduled')
  await seenByCore(page, busy)
  await page.goto('/')
  await expect(cardAt(page, busy)).toHaveAttribute('data-status', 'done', { timeout: 8000 })
  await expect(countOf(page, busy)).toHaveText('1')
  await cardAt(page, busy).click()
  await soon(cardAt(page, busy)).toHaveAttribute('data-status', 'background')
  await expect(countOf(page, busy)).toHaveText('1')
  await seenByCore(page, busy)

  // Something scheduled while a turn runs: working, counted.
  await say(page, 'timer')
  await expect(cardAt(page, busy)).toHaveAttribute('data-status', 'working')
  await expect(countOf(page, busy)).toHaveText('1')
  await expect(countOf(page, busy)).toHaveAttribute('data-tip', '1 scheduled')
})

test('background in the groups', async ({ page }) => {
  test.setTimeout(120_000)
  writeScript({ live: bgLive })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const idle = await start(page, root, 'hello', 'idle')
  const bg = await start(page, root, 'one sub', 'background')
  await seenByCore(page, bg)
  await page.goto('/')

  // Collapsed, a project with a background card and an idle one shows background.
  const project = sidebarOf(page).locator('[data-test=project]', {
    has: page.getByTestId('project-toggle').filter({ hasText: 'status-e2e' }),
  })
  const toggle = project.getByTestId('project-toggle')
  await toggle.click()
  await expect(project.getByTestId('group-worst')).toHaveAttribute(
    'aria-label',
    'Background tasks running',
  )
  await toggle.click()
  await expect(cardAt(page, idle)).toBeVisible()

  // The mark: dashed, still.
  const styleOf = (mark: ReturnType<Page['locator']>) =>
    mark.evaluate((el) => {
      const s = getComputedStyle(el)
      return { style: s.borderTopStyle, color: s.borderTopColor, animation: s.animationName }
    })
  const bgMark = cardAt(page, bg).locator('.mark-background')
  expect(await styleOf(bgMark)).toMatchObject({ style: 'dashed', animation: 'none' })

  // Grouped by status: between working and idle, named Background.
  const busy = await start(page, root, 'timer', 'working')
  await page.goto('/')
  await viewOption(page, 'group-by-status')
  await expect
    .poll(() =>
      sidebarOf(page)
        .locator('[data-test=status-group]')
        .evaluateAll((gs) => gs.map((g) => g.getAttribute('data-status'))),
    )
    .toEqual(['working', 'background', 'idle'])
  await expect(statusGroupOf(page, 'background').getByTestId('status-group-label')).toHaveText(
    'Background',
  )

  // The working color; with less motion, working is a still solid circle, background dashed.
  const workingMark = cardAt(page, busy).locator('.mark-working')
  expect((await styleOf(bgMark)).color).toBe((await styleOf(workingMark)).color)
  await page.emulateMedia({ reducedMotion: 'reduce' })
  expect(await styleOf(workingMark)).toMatchObject({ style: 'solid', animation: 'none' })
  expect(await styleOf(bgMark)).toMatchObject({ style: 'dashed' })
  await page.emulateMedia({ reducedMotion: null })
})
