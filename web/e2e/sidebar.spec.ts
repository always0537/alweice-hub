import { mkdirSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { expect, test, type Locator, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting as addEarlier,
  removeAgentsVia,
  rowsOf,
  sidebarOf,
  signIn,
  work,
  writeScript,
} from './helpers'

// The sidebar and the layout around it, against the core's script driver (see helpers.ts). Each
// test leaves without its agent (so without its conversations), with the script empty.
const AGENT = 'e2e sidebar'
// A second working folder, inside the shared one.
const sub = join(work, 'side-e2e')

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
  await removeAgentsVia(page.request, (name) => name === AGENT)
  rmSync(sub, { recursive: true, force: true })
})

/** Adds the existing conversation titled `title`, listed in `folder`; it is then shown. */
async function addExisting(page: Page, title: string, folder: string) {
  await addEarlier(page, title, folder)
  await expect(page.getByTestId('session-heading')).toHaveText(title)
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
const foldersOf = (page: Page) => sidebarOf(page).getByTestId('folder-name')
const cardOf = (page: Page, title: string) => rowsOf(page).filter({ hasText: title })

test('folders, order, search, filters and delete', async ({ page }) => {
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
  const toggles = sidebarOf(page).getByTestId('folder-toggle')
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

  // Filters: nothing works right now; Reset filters brings everything back.
  const working = sidebarOf(page).getByTestId('filter-working')
  await working.click()
  await expect(working).toHaveAttribute('aria-pressed', 'true')
  await expect(rowsOf(page)).toHaveCount(0)
  await search.fill('Gamma')
  await sidebarOf(page).getByRole('button', { name: 'Reset filters' }).click()
  await expect(working).toHaveAttribute('aria-pressed', 'false')
  await expect(search).toHaveValue('')
  await expect(titlesOf(page)).toHaveCount(3)

  // 5. A folder's + has the folder filled in, not to be changed, and lists what is there.
  const subRow = sidebarOf(page).getByTestId('folder').filter({ hasText: 'side-e2e' })
  await subRow.getByRole('button', { name: 'New conversation in side-e2e' }).click()
  const dialog = page.getByRole('dialog', { name: 'New conversation' })
  await expect(dialog.getByLabel('Working folder')).toHaveValue(sub)
  await expect(dialog.getByLabel('Working folder')).toHaveAttribute('readonly', '')
  await expect(dialog.getByLabel('Working folder')).not.toBeEditable()
  await page.locator('#new-conversation-pick').click()
  const options = page.locator('#new-conversation-pick-list [role=option]')
  await expect(options).toHaveCount(4)
  await expect(options.first()).toHaveText('New conversation')
  await expect(options.filter({ hasText: 'Beta' })).toContainText('Added')
  await expect(options.filter({ hasText: 'Beta' })).toHaveAttribute('aria-disabled', 'true')
  await page.keyboard.press('Escape')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toBeHidden()

  // 17. × asks first: Cancel keeps it, Remove takes it off; the address does not change.
  const url = page.url()
  await cardOf(page, 'Beta').hover()
  await cardOf(page, 'Beta').locator('..').getByRole('button', { name: 'Delete “Beta”' }).click()
  const confirm = page.getByRole('dialog', { name: 'Delete “Beta”' })
  await expect(confirm.getByTestId('remove-session-text')).toHaveText(
    `Remove "Beta" from Alweice Hub? The conversation stays in ${AGENT}'s own history; you can add it back later.`,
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

  // 21. A collapsed folder stays so after a reload, and opens for an address inside it.
  const gammaUrl = await cardOf(page, 'Gamma').getAttribute('href')
  await page.goto('/')
  const toggle = sidebarOf(page).getByTestId('folder-toggle')
  await toggle.click()
  await expect(toggle).toHaveAttribute('aria-expanded', 'false')
  await expect(rowsOf(page)).toHaveCount(0)
  await page.reload()
  await expect(toggle).toHaveAttribute('aria-expanded', 'false')
  await expect(rowsOf(page)).toHaveCount(0)
  await page.goto(gammaUrl!)
  await expect(toggle).toHaveAttribute('aria-expanded', 'true')
  await expect(cardOf(page, 'Gamma')).toHaveAttribute('aria-current', 'page')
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

  // 15. Working within 2 seconds of sending, also after a reload; the Working filter lists it.
  await say(page, 'take your time')
  const sent = Date.now()
  await expect(card).toHaveAttribute('data-status', 'working', { timeout: 2000 })
  await expect(card.getByRole('img', { name: 'Working' })).toBeVisible()
  await page.reload()
  await expect(card).toHaveAttribute('data-status', 'working')
  const working = sidebarOf(page).getByTestId('filter-working')
  await expect(working.getByTestId('filter-count')).toHaveText('1')
  await working.click()
  await expect(titlesOf(page)).toHaveText(['Alpha'])
  await working.click()
  await expect(titlesOf(page)).toHaveText(['Alpha', 'Beta'])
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
    await expect(page.getByTestId('session-heading')).toHaveText('Alpha')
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
    sidebar.getByTestId('filter-waiting'),
    sidebar.getByTestId('filter-working'),
    sidebar.getByTestId('folder-toggle'),
    sidebar.getByTestId('new-in-folder'),
    card,
    sidebar.getByTestId('delete-session'),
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
