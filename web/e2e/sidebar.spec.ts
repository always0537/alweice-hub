import { execFileSync } from 'node:child_process'
import { mkdirSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { expect, type Locator, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting as addEarlier,
  removeAgents,
  rowsOf,
  sidebarOf,
  signIn,
  startConversation,
  test,
  work,
  writeScript,
} from './helpers'

// The sidebar and the layout around it, against the core's script driver (see helpers.ts). Each
// test leaves without its agent (so without its conversations), with the script empty.
const AGENT = 'e2e sidebar'
// A second working folder, inside the shared one.
const sub = join(work, 'side-e2e')
// Where the git tests make their repos, worktrees and plain folder.
const gitRoot = join(work, 'git-e2e')

const S_A = '55555555-5555-4555-8555-555555555551'
const S_B = '55555555-5555-4555-8555-555555555552'
const S_C = '55555555-5555-4555-8555-555555555553'

const at = 1765000000
const history = (title: string) => ({
  items: [{ type: 'user', text: `About ${title}.` }],
  title,
  updatedAt: at,
})
const existing = (...titles: [string, string][]) => ({
  existing: titles.map(([agentSessionId, title]) => ({ agentSessionId, title, updatedAt: at })),
  history: Object.fromEntries(titles.map(([id, title]) => [id, history(title)])),
})

const done = { type: 'turn_ended', data: { reason: 'done' } }

test.beforeEach(() => {
  mkdirSync(sub, { recursive: true })
})

test.afterEach(async ({ page }) => {
  writeScript({})
  await page.emulateMedia({ reducedMotion: null })
  await removeAgents((name) => name === AGENT)
  rmSync(sub, { recursive: true, force: true })
  rmSync(gitRoot, { recursive: true, force: true, maxRetries: 5 })
})

/** Adds the existing conversation titled `title`, listed in `folder`; it is then shown. */
async function addExisting(page: Page, title: string, folder: string) {
  await addEarlier(page, title, folder)
  await expect(page.getByTestId('narrow-title')).toHaveText(title)
}

/** Resumes the conversation shown and waits until it can be written to. */
async function resume(page: Page) {
  await page.getByTestId('resume').click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
}

async function say(page: Page, words: string) {
  await page.getByTestId('chat-input').fill(words)
  await page.getByTestId('chat-input').press('Enter')
}

const titlesOf = (page: Page) => rowsOf(page).getByTestId('session-title')
const foldersOf = (page: Page) => sidebarOf(page).getByTestId('project-name')
const cardOf = (page: Page, title: string) => rowsOf(page).filter({ hasText: title })

test('folders, order, search and delete', async ({ page }) => {
  writeScript({
    ...existing([S_A, 'Alpha'], [S_B, 'Beta'], [S_C, 'Gamma']),
    live: {
      prompts: [
        {
          steps: [
            { type: 'text', data: { messageId: 'm1', delta: 'Sure.' } },
            { type: 'title', data: { title: 'Alpha renamed' } },
            done,
          ],
        },
      ],
    },
  })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)

  // 2. Two working folders, one conversation each: two groups, the newer one on top.
  await addExisting(page, 'Alpha', work)
  await addExisting(page, 'Beta', sub)
  await expect(foldersOf(page)).toHaveText(['side-e2e', 'work'])
  // Each folder shows its whole path on hover.
  const toggles = sidebarOf(page).getByTestId('project-toggle')
  await expect(toggles.nth(0)).toHaveAttribute('data-tip', sub)
  await expect(toggles.nth(1)).toHaveAttribute('data-tip', work)
  await expect(titlesOf(page)).toHaveText(['Beta', 'Alpha'])

  // Chatting in the lower one: new content and a new title, but neither it nor its folder moves.
  await cardOf(page, 'Alpha').click()
  await resume(page)
  await say(page, 'hello')
  await expect(page.locator('[data-item=assistant]')).toHaveText(['Sure.'])
  await expect(titlesOf(page)).toHaveText(['Beta', 'Alpha renamed'])
  await expect(foldersOf(page)).toHaveText(['side-e2e', 'work'])

  // A newly added one goes on top of its folder, and the folder to the top.
  await addExisting(page, 'Gamma', work)
  await expect(foldersOf(page)).toHaveText(['work', 'side-e2e'])
  await expect(titlesOf(page)).toHaveText(['Gamma', 'Alpha renamed', 'Beta'])
  await page.reload()
  await expect(foldersOf(page)).toHaveText(['work', 'side-e2e'])
  await expect(titlesOf(page)).toHaveText(['Gamma', 'Alpha renamed', 'Beta'])

  // 3. Search (title, folder, agent) and clearing it.
  const search = sidebarOf(page).getByRole('searchbox', { name: 'Search title, folder, agent' })
  await search.fill('SIDE-E2E')
  await expect(titlesOf(page)).toHaveText(['Beta'])
  await search.fill('renamed')
  await expect(titlesOf(page)).toHaveText(['Alpha renamed'])
  await search.fill(AGENT)
  await expect(titlesOf(page)).toHaveCount(3)
  await search.fill('nothing like it')
  await expect(rowsOf(page)).toHaveCount(0)
  await expect(sidebarOf(page).getByText('No matching conversations')).toBeVisible()
  await sidebarOf(page).getByRole('button', { name: 'Clear search' }).click()
  await expect(search).toHaveValue('')
  await expect(titlesOf(page)).toHaveCount(3)

  // 5. A folder's + has the folder filled in, not to be changed, and lists what is there.
  const subRow = sidebarOf(page).getByTestId('project').filter({ hasText: 'side-e2e' })
  await subRow.getByRole('button', { name: 'New conversation in side-e2e' }).click()
  const dialog = page.getByRole('dialog', { name: 'New conversation' })
  await expect(dialog.getByLabel('Working folder')).toHaveValue(sub)
  await expect(dialog.getByLabel('Working folder')).toHaveAttribute('readonly', '')
  await expect(dialog.getByLabel('Working folder')).not.toBeEditable()
  await page.locator('#new-conversation-pick').click()
  const options = page.locator('#new-conversation-pick-list [role=option]')
  await expect(options).toHaveCount(4)
  await expect(options.first()).toHaveText('New conversation')
  await page.keyboard.press('Escape')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toBeHidden()

  // 17. × asks first: Cancel keeps it, Remove takes it off; the address does not change.
  const url = page.url()
  await cardOf(page, 'Beta').hover()
  await cardOf(page, 'Beta').locator('..').getByRole('button', { name: 'Delete “Beta”' }).click()
  const confirm = page.getByRole('dialog', { name: 'Delete “Beta”' })
  await expect(confirm.getByTestId('remove-session-text')).toHaveText(
    `Remove "Beta" from Alweice Hub? The conversation stays in ${AGENT}'s own history; you can bring it back later with /resume.`,
  )
  expect(page.url()).toBe(url)
  await confirm.getByRole('button', { name: 'Cancel' }).click()
  await expect(confirm).toBeHidden()
  await expect(titlesOf(page)).toHaveCount(3)
  await cardOf(page, 'Beta').hover()
  await cardOf(page, 'Beta').locator('..').getByRole('button', { name: 'Delete “Beta”' }).click()
  await confirm.getByRole('button', { name: 'Remove' }).click()
  await expect(confirm).toBeHidden()
  await expect(titlesOf(page)).toHaveText(['Gamma', 'Alpha renamed'])
  await expect(foldersOf(page)).toHaveText(['work'])
  expect(page.url()).toBe(url)
})

test('turn state shows on the card', async ({ page }) => {
  // Long enough for a reload while the turn still runs, also on a slow runner.
  const TURN_MS = 10_000
  writeScript({
    ...existing([S_A, 'Alpha'], [S_B, 'Beta']),
    live: { prompts: [{ steps: [{ delayMs: TURN_MS }, done] }] },
  })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addExisting(page, 'Beta', work)
  await addExisting(page, 'Alpha', work)
  await resume(page)
  const card = cardOf(page, 'Alpha')
  await expect(card).toHaveAttribute('data-status', 'idle')

  // 15. Working within 2 seconds of sending, also after a reload.
  await say(page, 'take your time')
  const sent = Date.now()
  await expect(card).toHaveAttribute('data-status', 'working', { timeout: 2000 })
  await expect(card.getByRole('img', { name: 'Working' })).toBeVisible()
  await page.reload()
  await expect(card).toHaveAttribute('data-status', 'working')
  expect(Date.now() - sent).toBeLessThan(TURN_MS)

  // Idle within 2 seconds of the turn's end.
  const left = Math.max(0, sent + TURN_MS - Date.now())
  await expect(card).toHaveAttribute('data-status', 'idle', { timeout: left + 2000 })
})

test('theme is kept', async ({ browser }) => {
  const context = await browser.newContext()
  const page = await context.newPage()
  try {
    await signIn(page)
    const html = page.locator('html')
    await expect(html).toHaveAttribute('data-theme', 'monokai')
    const theme = sidebarOf(page).getByRole('button', { name: 'Color theme' })
    await expect(theme).toHaveAttribute('data-tip', 'Light')
    await theme.click()
    await expect(html).toHaveAttribute('data-theme', 'light')
    await expect(theme).toHaveAttribute('data-tip', 'Monokai')
    await page.reload()
    await expect(html).toHaveAttribute('data-theme', 'light')

    // A new browser with what this one kept.
    const kept = await browser.newContext({ storageState: await context.storageState() })
    try {
      const again = await kept.newPage()
      await again.goto('/')
      await expect(sidebarOf(again)).toBeVisible()
      await expect(again.locator('html')).toHaveAttribute('data-theme', 'light')
    } finally {
      await kept.close()
    }
  } finally {
    await context.close()
  }
})

test('narrow screens use a drawer', async ({ page }) => {
  writeScript(existing([S_A, 'Alpha']))
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addExisting(page, 'Alpha', work)
  const fits = () =>
    page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)

  for (const width of [760, 375]) {
    await page.setViewportSize({ width, height: 700 })
    await page.goto('/')
    // 9. Closed at first; the button opens it, the backdrop closes it.
    await expect(sidebarOf(page)).toBeHidden()
    expect(await fits()).toBe(true)
    const openList = page.getByRole('button', { name: 'Open conversation list' })
    await openList.click()
    await expect(sidebarOf(page)).toBeVisible()
    await page.getByTestId('scrim').click({ position: { x: width - 10, y: 350 } })
    await expect(sidebarOf(page)).toBeHidden()

    // Picking a conversation closes it too.
    await openList.click()
    await cardOf(page, 'Alpha').click()
    await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
    await expect(sidebarOf(page)).toBeHidden()
    await expect(page.getByTestId('narrow-title')).toHaveText('Alpha')
    expect(await fits()).toBe(true)
  }
  await page.setViewportSize({ width: 1280, height: 720 })
})

test('focus is visible and nothing moves when asked', async ({ page }) => {
  writeScript({
    ...existing([S_A, 'Alpha']),
    live: { prompts: [{ steps: [{ delayMs: 60_000 }, done] }] },
  })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addExisting(page, 'Alpha', work)
  await resume(page)
  await say(page, 'go on')
  const card = cardOf(page, 'Alpha')
  await expect(card).toHaveAttribute('data-status', 'working')

  // 10. Each stop of the keyboard in the sidebar shows where focus is.
  const sidebar = sidebarOf(page)
  const stops: Locator[] = [
    sidebar.getByRole('button', { name: 'New conversation', exact: true }),
    sidebar.getByRole('searchbox'),
    sidebar.getByTestId('project-toggle'),
    sidebar.getByTestId('new-in-folder'),
    card,
    sidebar.getByTestId('delete-session'),
    sidebar.getByTestId('pin-session'),
    sidebar.getByTestId('agent-settings'),
    sidebar.getByTestId('theme'),
    sidebar.getByTestId('sign-out'),
    sidebar.getByRole('separator'),
  ]
  // Start just before the sidebar's first button.
  await sidebar.getByText('Alweice Hub').click()
  for (const stop of stops) {
    let reached = false
    for (let i = 0; i < 40 && !reached; i++) {
      await page.keyboard.press('Tab')
      reached = await stop.evaluate((el) => el === document.activeElement)
    }
    expect(reached, `Tab reaches ${stop}`).toBe(true)
    const shown = await stop.evaluate((el) => {
      const style = getComputedStyle(el)
      return style.outlineStyle !== 'none' || style.boxShadow !== 'none'
    })
    expect(shown, `focus shows on ${stop}`).toBe(true)
  }
  // The delete button is seen once focus is in its card.
  await card.focus()
  await expect(sidebar.getByTestId('delete-session')).toHaveCSS('opacity', '1')

  // Something moves (the working mark), until reduced motion is asked for.
  await page.locator('body').click({ position: { x: 900, y: 5 } })
  expect(await page.evaluate(() => document.getAnimations().length)).toBeGreaterThan(0)
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.reload()
  await expect(card).toHaveAttribute('data-status', 'working')
  await page.waitForTimeout(300)
  expect(await page.evaluate(() => document.getAnimations().length)).toBe(0)
})

test('signing out stays signed out on back', async ({ page }) => {
  writeScript(existing([S_A, 'Alpha']))
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addExisting(page, 'Alpha', work)
  await expect(page.getByTestId('item')).toHaveCount(1)

  // 18.
  const signOut = sidebarOf(page).getByRole('button', { name: 'Sign out' })
  await expect(signOut).toHaveAttribute('data-tip', 'Sign out')
  await signOut.click()
  await expect(page).toHaveURL(/\/login$/)
  await page.goBack()
  await expect(page).toHaveURL(/\/login$/)
  await expect(page.getByLabel('Password')).toBeVisible()
  await expect(page.getByTestId('item')).toHaveCount(0)
  await expect(page.getByTestId('sidebar')).toHaveCount(0)
})

// Grouping by git, against real repos made with this machine's git (the core probes with the
// same git). Run without a shell, only under `gitRoot`, and never with the user's git identity.
/** Runs git in `cwd`; returns what it prints, trimmed. */
function git(cwd: string, ...args: string[]): string {
  return execFileSync(
    'git',
    ['-C', cwd, '-c', 'user.name=test', '-c', 'user.email=test@example.invalid', ...args],
    { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] },
  ).trim()
}

/** A new repo at `path` on `main`, with one empty commit. */
function makeRepo(path: string) {
  mkdirSync(path, { recursive: true })
  git(path, 'init', '-b', 'main')
  git(path, 'commit', '--allow-empty', '-m', 'init')
}

/**
 * Under `gitRoot`: the repo `app` (with a folder `web`) and its worktrees `app-wt1` on `feat-a`
 * and `app-wt2` on `feat-b`, the repo `solo` with no worktree, and `notes`, a folder not in git.
 */
function makeFolders() {
  rmSync(gitRoot, { recursive: true, force: true, maxRetries: 5 })
  const app = join(gitRoot, 'app')
  makeRepo(app)
  mkdirSync(join(app, 'web'))
  git(app, 'worktree', 'add', join(gitRoot, 'app-wt1'), '-b', 'feat-a')
  git(app, 'worktree', 'add', join(gitRoot, 'app-wt2'), '-b', 'feat-b')
  makeRepo(join(gitRoot, 'solo'))
  mkdirSync(join(gitRoot, 'notes'))
  return {
    app,
    web: join(app, 'web'),
    wt1: join(gitRoot, 'app-wt1'),
    wt2: join(gitRoot, 'app-wt2'),
    wt3: join(gitRoot, 'app-wt3'),
    solo: join(gitRoot, 'solo'),
    notes: join(gitRoot, 'notes'),
  }
}

const projectNamesOf = (page: Page) => sidebarOf(page).getByTestId('project-name')
const workspaceLabelsOf = (page: Page) => sidebarOf(page).getByTestId('workspace-label')
/** The project whose row shows exactly `name`. */
const projectOf = (page: Page, name: string) =>
  sidebarOf(page)
    .getByTestId('project')
    .filter({ has: page.getByTestId('project-name').getByText(name, { exact: true }) })
/** The workspace whose row shows exactly `label`. */
const workspaceOf = (page: Page, label: string) =>
  sidebarOf(page)
    .getByTestId('workspace')
    .filter({ has: page.getByTestId('workspace-label').getByText(label, { exact: true }) })
/** The row of a project or a workspace, without what is under it. */
const rowOf = (group: Locator) => group.locator(':scope > div').first()

/**
 * Starts a conversation in `folder` saying `text`, and waits until it is on the list (`count`
 * conversations then) and its turn is over (`status`); returns its address.
 */
async function start(page: Page, folder: string, text: string, count: number, status = 'idle') {
  await startConversation(page, folder, text)
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  await expect(rowsOf(page)).toHaveCount(count)
  const url = new URL(page.url()).pathname
  await expect(rowsOf(page).and(page.locator(`[href="${url}"]`))).toHaveAttribute(
    'data-status',
    status,
  )
  return url
}

test('projects and workspaces follow git', async ({ page }) => {
  const f = makeFolders()
  writeScript({ live: { prompts: [{ steps: [done] }] } })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)

  // 1, 24. A worktree alone: one project, named after the repo, with the branch and its icon.
  await start(page, f.wt1, 'one', 1)
  await expect(projectNamesOf(page)).toHaveText(['app · feat-a'], { timeout: 10_000 })
  await expect(sidebarOf(page).getByTestId('project-icon')).toHaveAttribute('data-icon', 'worktree')
  // A repo with only its main checkout.
  await start(page, f.solo, 'two', 2)
  await expect(projectNamesOf(page)).toHaveText(['solo · main', 'app · feat-a'], {
    timeout: 10_000,
  })
  await expect(rowOf(projectOf(page, 'solo · main')).getByTestId('project-icon')).toHaveAttribute(
    'data-icon',
    'main',
  )

  // 2. The main checkout and another worktree: one project `app` with three workspaces, newest
  // first, and no project of its own for app-wt1.
  await start(page, f.app, 'three', 3)
  await start(page, f.wt2, 'four', 4)
  await expect(projectNamesOf(page)).toHaveText(['app', 'solo · main'], { timeout: 10_000 })
  await expect(workspaceLabelsOf(page)).toHaveText(['feat-b', 'main', 'feat-a'], {
    timeout: 10_000,
  })
  const icons = sidebarOf(page).getByTestId('workspace-icon')
  await expect(icons).toHaveCount(3)
  expect(await icons.evaluateAll((all) => all.map((i) => i.getAttribute('data-icon')))).toEqual([
    'worktree',
    'main',
    'worktree',
  ])
  const app = projectOf(page, 'app')
  await expect(rowOf(app).getByTestId('project-icon')).toHaveCount(0)
  await expect(rowOf(app).getByTestId('new-in-folder')).toHaveCount(0)

  // 3. A subfolder is a workspace of its own, its cards apart from the root's.
  await start(page, f.web, 'five', 5)
  await expect(workspaceLabelsOf(page)).toHaveText(['web · main', 'feat-b', 'main', 'feat-a'], {
    timeout: 10_000,
  })
  await expect(workspaceOf(page, 'web · main').getByTestId('session')).toHaveCount(1)
  await expect(workspaceOf(page, 'main').getByTestId('session')).toHaveCount(1)
  // 4. A folder not in git: its name, the folder icon, no branch, nothing about git.
  await start(page, f.notes, 'six', 6)
  await expect(projectNamesOf(page)).toHaveText(['notes', 'app', 'solo · main'], {
    timeout: 10_000,
  })
  const notes = rowOf(projectOf(page, 'notes'))
  await expect(notes.getByTestId('project-icon')).toHaveAttribute('data-icon', 'folder')
  await expect(notes.getByTestId('git-unreadable')).toHaveCount(0)
  await expect(notes.getByTestId('project-toggle')).not.toContainText('·')

  // 5. Detached HEAD, outside Hub: within 5 seconds, with the commit, and why on hover.
  git(f.wt2, 'checkout', '--detach')
  const sha = git(f.wt2, 'rev-parse', '--short=7', 'HEAD')
  await expect(workspaceLabelsOf(page)).toHaveText(
    ['web · main', `detached @ ${sha}`, 'main', 'feat-a'],
    { timeout: 5000 },
  )
  await expect(
    workspaceOf(page, `detached @ ${sha}`).getByTestId('workspace-toggle'),
  ).toHaveAttribute('data-tip', /Not on any branch/)
  // 6. Another branch, outside Hub: within 5 seconds, no reload.
  git(f.wt1, 'checkout', '-b', 'feat-a2')
  await expect(workspaceLabelsOf(page)).toHaveText(
    ['web · main', `detached @ ${sha}`, 'main', 'feat-a2'],
    { timeout: 5000 },
  )

  // 7. The worktree's folder deleted: within 5 seconds it says so and its + is disabled; its
  // conversation is still listed and opens.
  rmSync(f.wt1, { recursive: true, force: true, maxRetries: 5 })
  const gone = workspaceOf(page, 'feat-a2')
  await expect(gone.getByTestId('folder-missing')).toHaveText('Folder not found', {
    timeout: 5000,
  })
  await expect(gone.getByTestId('new-in-folder')).toBeDisabled()
  await expect(gone.getByTestId('session')).toHaveCount(1)
  const goneUrl = await gone.getByTestId('session').getAttribute('href')
  await page.goto('/')
  await gone.getByTestId('session').click()
  await expect(page).toHaveURL(new RegExp(`${goneUrl}$`))
  await expect(gone.getByTestId('session')).toHaveAttribute('aria-current', 'page')

  // 25. Made again at the same path: within 5 seconds the mark goes, + works, the new branch.
  git(f.app, 'worktree', 'prune')
  git(f.app, 'worktree', 'add', f.wt1, '-b', 'feat-a3')
  const back = workspaceOf(page, 'feat-a3')
  await expect(back).toHaveCount(1, { timeout: 5000 })
  await expect(back.getByTestId('folder-missing')).toHaveCount(0, { timeout: 5000 })
  await expect(back.getByTestId('new-in-folder')).toBeEnabled()
  await expect(sidebarOf(page).getByTestId('folder-missing')).toHaveCount(0)
  // Its conversation removed with the card's delete button.
  const card = back.getByTestId('session')
  await card.hover()
  await back.getByTestId('delete-session').click()
  const confirm = page.getByRole('dialog', { name: /^Delete / })
  await confirm.getByRole('button', { name: 'Remove' }).click()
  await expect(confirm).toBeHidden()
  await expect(rowsOf(page)).toHaveCount(5)
  await expect(workspaceLabelsOf(page)).toHaveText(['web · main', `detached @ ${sha}`, 'main'])

  // 8. A new worktree made outside Hub: a new workspace of `app`, not a project of its own.
  git(f.app, 'worktree', 'add', f.wt3, '-b', 'feat-c')
  await start(page, f.wt3, 'seven', 6)
  await expect(projectNamesOf(page)).toHaveText(['app', 'notes', 'solo · main'], {
    timeout: 10_000,
  })
  await expect(workspaceLabelsOf(page)).toHaveText(
    ['feat-c', 'web · main', `detached @ ${sha}`, 'main'],
    { timeout: 10_000 },
  )
  await expect(rowOf(workspaceOf(page, 'feat-c')).getByTestId('workspace-icon')).toHaveAttribute(
    'data-icon',
    'worktree',
  )
})

test('collapsing and search', async ({ page }) => {
  const f = makeFolders()
  const request = {
    type: 'request',
    data: {
      requestId: 'r1',
      kind: 'permission',
      title: 'Run',
      body: null,
      options: [
        { id: 'allow', label: 'Allow' },
        { id: 'deny', label: 'Deny' },
      ],
    },
  }
  writeScript({ live: { prompts: [{ match: 'ask', steps: [request] }, { steps: [done] }] } })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const wt1 = await start(page, f.wt1, 'hello', 1)
  await start(page, f.app, 'hello', 2)
  const wt2 = await start(page, f.wt2, 'ask first', 3, 'waiting')
  await start(page, f.solo, 'ask again', 4, 'waiting')
  await expect(projectNamesOf(page)).toHaveText(['solo · main', 'app'], { timeout: 10_000 })
  await expect(workspaceLabelsOf(page)).toHaveText(['feat-b', 'main', 'feat-a'], {
    timeout: 10_000,
  })

  // 21. Collapsed: how many, and the status that most needs you; kept over a reload.
  await page.goto('/')
  const appRow = rowOf(projectOf(page, 'app'))
  const soloRow = rowOf(projectOf(page, 'solo · main'))
  await appRow.getByTestId('project-toggle').click()
  await soloRow.getByTestId('project-toggle').click()
  for (const row of [appRow, soloRow]) {
    await expect(row.getByTestId('project-toggle')).toHaveAttribute('aria-expanded', 'false')
  }
  await expect(rowsOf(page)).toHaveCount(0)
  await expect(appRow.getByTestId('group-count')).toHaveText('3')
  await expect(appRow.getByTestId('group-worst')).toHaveAttribute('aria-label', 'Needs you')
  await expect(soloRow.getByTestId('group-count')).toHaveText('1')
  await page.reload()
  for (const row of [appRow, soloRow]) {
    await expect(row.getByTestId('project-toggle')).toHaveAttribute('aria-expanded', 'false')
  }
  await expect(rowsOf(page)).toHaveCount(0)
  // An address in a collapsed group opens it.
  await page.goto(wt1)
  await expect(appRow.getByTestId('project-toggle')).toHaveAttribute('aria-expanded', 'true')
  await expect(rowsOf(page).and(page.locator(`[href="${wt1}"]`))).toHaveAttribute(
    'aria-current',
    'page',
  )
  await expect(soloRow.getByTestId('project-toggle')).toHaveAttribute('aria-expanded', 'false')
  await soloRow.getByTestId('project-toggle').click()
  await expect(rowsOf(page)).toHaveCount(4)

  const sidebar = sidebarOf(page)
  // 22. Search matches the branch.
  const search = sidebar.getByRole('searchbox', { name: 'Search title, folder, agent' })
  await search.fill('feat-b')
  await expect(rowsOf(page)).toHaveCount(1)
  await expect(rowsOf(page)).toHaveAttribute('href', wt2)
  await search.fill('')
  await expect(rowsOf(page)).toHaveCount(4)
  // Nothing found: the words alone; the ✕ brings the list back.
  await search.fill('nothing like it')
  await expect(rowsOf(page)).toHaveCount(0)
  const none = sidebar.getByTestId('no-matching')
  await expect(none).toBeVisible()
  await expect(none).toHaveText('No matching conversations')
  await sidebar.getByRole('button', { name: 'Clear search' }).click()
  await expect(search).toHaveValue('')
  await expect(rowsOf(page)).toHaveCount(4)
  await expect(none).toHaveCount(0)

  // The view options still offer grouping by status.
  await sidebar.getByTestId('view-options').click()
  await expect(page.getByTestId('view-menu').getByTestId('group-by-status')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('view-menu')).toBeHidden()
})

/** A box's indent (left margin plus left padding, without the border) and its left border. */
const indentOf = (l: Locator) =>
  l.evaluate((el) => {
    const s = getComputedStyle(el)
    return {
      indent: parseFloat(s.marginLeft) + parseFloat(s.paddingLeft),
      width: s.borderLeftWidth,
      style: s.borderLeftStyle,
    }
  })
const LIST = { indent: 16, width: '1px', style: 'solid' }

/** The left edge of `l`. */
async function leftOf(l: Locator) {
  const box = await l.boundingBox()
  expect(box).not.toBeNull()
  return box!.x
}

/** How far a card's title and its second line sit from the card's left edge. */
async function insideOf(card: Locator) {
  const left = await leftOf(card)
  const second = card.getByTestId('session-agent').or(card.getByTestId('session-where')).first()
  return {
    title: (await leftOf(card.getByTestId('session-title'))) - left,
    second: (await leftOf(second)) - left,
  }
}

/** Picks a choice of the view options (`group-by-status`, …). */
async function viewOption(page: Page, choice: string) {
  await sidebarOf(page).getByTestId('view-options').click()
  const menu = page.getByTestId('view-menu')
  await expect(menu).toBeVisible()
  await menu.getByTestId(choice).click()
  await expect(menu).toBeHidden()
}

test('indents are narrow and have guide lines', async ({ page }) => {
  const f = makeFolders()
  writeScript({ live: { prompts: [{ steps: [done] }] } })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)

  // A project with two workspaces: each indented 14px, its card list 16px more, each with a line.
  await start(page, f.app, 'one', 1)
  await start(page, f.wt1, 'two', 2)
  const app = projectOf(page, 'app')
  await expect(app.getByTestId('workspace')).toHaveCount(2, { timeout: 10_000 })
  for (const label of ['main', 'feat-a']) {
    const ws = workspaceOf(page, label)
    const list = ws.getByTestId('card-list')
    await expect(list).toBeVisible()
    expect(await indentOf(ws)).toEqual({ indent: 14, width: '1px', style: 'solid' })
    expect(await indentOf(list)).toEqual(LIST)
  }
  // A card sits 14 + 1 + 16 + 1 = 32px in from the project's row.
  const inWorkspace = workspaceOf(page, 'feat-a').getByTestId('session')
  const deep = (await leftOf(inWorkspace)) - (await leftOf(rowOf(app)))
  expect(deep).toBeGreaterThanOrEqual(30)
  expect(deep).toBeLessThanOrEqual(32)

  // A project with one workspace: only the card list, 16 + 1 = 17px in.
  const url = await start(page, f.solo, 'three', 3)
  const solo = projectOf(page, 'solo · main')
  await expect(solo).toBeVisible({ timeout: 10_000 })
  const soloList = solo.getByTestId('card-list')
  await expect(soloList).toBeVisible()
  expect(await indentOf(soloList)).toEqual(LIST)
  const soloCard = soloList.getByTestId('session')
  const shallow = (await leftOf(soloCard)) - (await leftOf(rowOf(solo)))
  expect(shallow).toBeGreaterThanOrEqual(16.5)
  expect(shallow).toBeLessThanOrEqual(17.5)

  // Inside, the cards are laid out the same at either depth.
  const a = await insideOf(inWorkspace)
  const b = await insideOf(soloCard)
  expect(Math.abs(a.title - b.title)).toBeLessThanOrEqual(0.5)
  expect(Math.abs(a.second - b.second)).toBeLessThanOrEqual(0.5)

  // Pinned: the same card list.
  await soloCard.hover()
  await sidebarOf(page)
    .locator('li', { has: page.locator(`[href="${url}"]`) })
    .getByTestId('pin-session')
    .click()
  const pinned = sidebarOf(page).getByTestId('pinned')
  await expect(pinned.getByTestId('session')).toHaveAttribute('href', url)
  await expect(pinned.getByTestId('card-list')).toBeVisible()
  expect(await indentOf(pinned.getByTestId('card-list'))).toEqual(LIST)

  // Grouped by status: the same card list in each group.
  await viewOption(page, 'group-by-status')
  const groups = sidebarOf(page).getByTestId('status-group')
  await expect(groups.first()).toBeVisible()
  const lists = groups.getByTestId('card-list')
  await expect(lists).toHaveCount(await groups.count())
  for (const list of await lists.all()) {
    await expect(list).toBeVisible()
    expect(await indentOf(list)).toEqual(LIST)
  }
})
