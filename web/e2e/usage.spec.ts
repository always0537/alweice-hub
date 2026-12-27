import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, type Page } from '@playwright/test'
import {
  addAgent,
  agentIdOf,
  home,
  lastFolderFilledIn,
  openNewConversation,
  removeAgents,
  rowsOf,
  sidebarOf,
  signIn,
  test,
  work,
  writeQuotaScript,
  writeScript,
} from './helpers'

// The agents' quota above the sidebar's footer (PRD-17, PRD-22), against the core's quota script
// and session script (see helpers.ts). Folded by default: on the address of a conversation it
// shows that agent only. Each test leaves without its agents, with both scripts empty and
// without the second config folder it makes.
const AGENT = 'e2e usage'
const AGENT2 = 'e2e usage two'
const FOLDER2 = '.claude-e2e2'

// The resets, with 90 seconds to spare so that the countdown shows the same minute on any
// machine: 3 hours and 4 days 20 hours from now.
const now = Math.floor(Date.now() / 1000)
const R5 = now + 3 * 3600 + 90
const R7 = now + 4 * 86400 + 20 * 3600 + 90
const window5h = (usedBp: number) => ({ id: '5h', label: '5h', usedBp, resetsAt: R5 })
const CLAUDE = {
  groups: [
    {
      id: 'main',
      label: null,
      title: null,
      windows: [
        window5h(2010),
        { id: '7d', label: '7d', usedBp: 8680, resetsAt: R7 },
        { id: 'model:Fable', label: 'Fable', usedBp: 0, resetsAt: R7 },
      ],
    },
  ],
}
const ONLY_5H = { groups: [{ id: 'main', label: null, title: null, windows: [window5h(1000)] }] }
// Two labelled groups, as agy's quota comes: the panel looks at the data only.
const GROUPS = {
  groups: [
    {
      id: 'gemini',
      label: 'Gemini',
      title: 'Gemini Models',
      windows: [
        { id: '5h', label: '5h', usedBp: 30, resetsAt: R5 },
        { id: '7d', label: '7d', usedBp: 514, resetsAt: R7 },
      ],
    },
    {
      id: '3p',
      label: 'Claude/GPT',
      title: 'Claude and GPT models',
      windows: [
        { id: '5h', label: '5h', usedBp: 0, resetsAt: null },
        { id: '7d', label: '7d', usedBp: 0, resetsAt: null },
      ],
    },
  ],
}

// Steps of the session script.
const done = { type: 'turn_ended', data: { reason: 'done' } }
const quotaStep = (windows: unknown[]) => ({ type: 'quota', data: { windows } })

test.afterEach(async () => {
  writeQuotaScript({})
  writeScript({})
  await removeAgents((name) => name === AGENT || name === AGENT2)
  rmSync(join(home, FOLDER2), { recursive: true, force: true })
})

const panelOf = (page: Page) => sidebarOf(page).getByTestId('usage-panel')
const toggleOf = (page: Page) => panelOf(page).getByTestId('usage-toggle')
const bodyOf = (page: Page) => panelOf(page).getByTestId('usage-body')
const rowsIn = (page: Page) => panelOf(page).getByTestId('usage-row')
const rowOf = (page: Page, agentId: string) =>
  panelOf(page).locator(`[data-test=usage-row][data-agent="${agentId}"]`)
const windowOf = (page: Page, agentId: string, id: string) =>
  rowOf(page, agentId).locator(`[data-test=usage-window][data-window="${id}"]`)

/** A second signed-in Claude config folder in the fake home. */
function secondFolder() {
  mkdirSync(join(home, FOLDER2), { recursive: true })
  writeFileSync(join(home, FOLDER2, '.credentials.json'), '{}')
}

/**
 * Starts a conversation of `agent` (the first ready one when not given) in the work folder;
 * waits for the composer. Answers its id.
 */
async function newSession(page: Page, agent?: string): Promise<string> {
  const dialog = await openNewConversation(page)
  if (agent) {
    await dialog.locator('#new-conversation-agent').click()
    await dialog.getByRole('option', { name: agent, exact: true }).click()
    await expect(dialog.locator('#new-conversation-agent')).toContainText(agent)
  }
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  await expect(page.getByTestId('chat-input')).toBeVisible()
  return page.url().split('/').pop()!
}

/** Removes the conversation `id` with its card's ×, after confirming. */
async function deleteSession(page: Page, id: string) {
  const card = rowsOf(page).and(page.locator(`[href="/sessions/${id}"]`))
  await card.hover()
  await card.locator('..').getByTestId('delete-session').click()
  await page.getByTestId('confirm-remove-session').click()
  await expect(card).toHaveCount(0)
}

/** The text of the tooltip shown on hovering `target`. */
async function tipOn(page: Page, target: ReturnType<Page['locator']>) {
  await target.hover()
  const tip = page.getByRole('tooltip')
  await expect(tip).toBeVisible()
  return tip
}

test('usage rows follow the conversations', async ({ page }) => {
  writeScript({
    live: { prompts: [{ steps: [quotaStep([window5h(4200)]), done] }] },
  })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const id = await agentIdOf(page, AGENT)
  writeQuotaScript({ [id]: { quota: CLAUDE } })

  // No conversation of the agent yet: no panel.
  await expect(sidebarOf(page).getByTestId('settings')).toBeVisible()
  await expect(panelOf(page)).toHaveCount(0)

  // A conversation, on the address: folded, its agent's row, read as soon as it appears.
  const first = await newSession(page)
  await expect(toggleOf(page)).toHaveAttribute('aria-expanded', 'false')
  await expect(toggleOf(page)).toHaveText('Usage')
  const row = rowOf(page, id)
  await expect(rowsIn(page)).toHaveCount(1)
  await expect(row).toHaveCount(1)
  await expect(row.getByTestId('usage-name')).toHaveText(AGENT)
  await expect(row.getByTestId('usage-window-label')).toHaveText(['5h', '7d', 'Fable'])
  await expect(row.getByTestId('usage-percent')).toHaveText(['20%', '86%', '0%'])
  await expect(windowOf(page, id, '5h').getByTestId('usage-reset')).toHaveText(/^3h [01]m$/)
  await expect(windowOf(page, id, '7d').getByTestId('usage-reset')).toHaveText(/^4d 20h$/)
  await expect(windowOf(page, id, '7d').getByTestId('usage-percent')).toHaveClass(/text-caution/)

  // Right above the footer, outside the list's scrolling.
  const place = await panelOf(page).evaluate((el) => ({
    inScroll: el.closest('.overflow-y-auto') !== null,
    footerNext: el.nextElementSibling?.querySelector('[data-test=settings]') !== null,
  }))
  expect(place).toEqual({ inScroll: false, footerNext: true })
  const panelBox = (await panelOf(page).boundingBox())!
  const footerBox = (await sidebarOf(page).getByTestId('settings').boundingBox())!
  expect(panelBox.y + panelBox.height).toBeLessThanOrEqual(footerBox.y)
  expect(footerBox.y - (panelBox.y + panelBox.height)).toBeLessThan(16)

  // The search does not take the row away.
  await sidebarOf(page).getByTestId('search').fill('nothing like it')
  await expect(sidebarOf(page).getByTestId('no-matching')).toBeVisible()
  await expect(row).toHaveCount(1)
  await sidebarOf(page).getByTestId('search').fill('')

  // A turn brings its 5h window: only that one changes.
  await page.getByTestId('chat-input').fill('Look around')
  await page.getByTestId('chat-input').press('Enter')
  await expect(windowOf(page, id, '5h').getByTestId('usage-percent')).toHaveText('42%')
  await expect(windowOf(page, id, '7d').getByTestId('usage-percent')).toHaveText('86%')
  await expect(windowOf(page, id, 'model:Fable').getByTestId('usage-percent')).toHaveText('0%')

  // The second agent's conversation: folded, only its row.
  secondFolder()
  await addAgent(page, `~/${FOLDER2}`, AGENT2)
  const id2 = await agentIdOf(page, AGENT2)
  writeQuotaScript({ [id]: { quota: CLAUDE }, [id2]: { quota: ONLY_5H } })
  const second = await newSession(page, AGENT2)
  const row2 = rowOf(page, id2)
  await expect(rowsIn(page)).toHaveCount(1)
  await expect(row2.getByTestId('usage-percent')).toHaveText(['10%'])

  // Back on the first conversation: its row.
  await rowsOf(page).and(page.locator(`[href="/sessions/${first}"]`)).click()
  await expect(page).toHaveURL(new RegExp(`/sessions/${first}$`))
  await expect(rowsIn(page)).toHaveCount(1)
  await expect(row).toHaveCount(1)

  // No conversation on the address (or one not on the list): the title row only.
  await page.goto('/')
  await expect(toggleOf(page)).toBeVisible()
  await expect(rowsIn(page)).toHaveCount(0)
  // One not on the list opens as a tab while the list is read, then closes to the tab next to
  // it, the second conversation (PRD-37): its row.
  await page.goto('/sessions/nope')
  await expect(page).toHaveURL(new RegExp(`/sessions/${second}$`))
  await expect(toggleOf(page)).toBeVisible()
  await expect(rowsIn(page)).toHaveCount(1)
  await expect(row2).toHaveCount(1)

  // Open: both.
  await page.goto('/')
  await toggleOf(page).click()
  await expect(rowsIn(page)).toHaveCount(2)

  // Removing an agent's last conversation takes its row away; the last row, the panel.
  await deleteSession(page, first)
  await expect(row).toHaveCount(0)
  await expect(row2).toHaveCount(1)
  await deleteSession(page, second)
  await expect(panelOf(page)).toHaveCount(0)
})

test('usage shows reading failures', async ({ page }) => {
  writeScript({ live: { prompts: [] } })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const id = await agentIdOf(page, AGENT)

  // Never read: the short word, why on hover.
  writeQuotaScript({ [id]: { error: { kind: 'not_signed_in' } } })
  const first = await newSession(page)
  const short = rowOf(page, id).getByTestId('usage-short')
  await expect(short).toHaveText('Not signed in')
  await expect(short).toHaveClass(/text-rail-faint/)
  await expect(await tipOn(page, short)).toContainText('Sign in from Agent settings.')

  // Read: the numbers.
  writeQuotaScript({ [id]: { quota: CLAUDE } })
  await deleteSession(page, first)
  await expect(panelOf(page)).toHaveCount(0)
  await newSession(page)
  await expect(rowOf(page, id).getByTestId('usage-percent')).toHaveText(['20%', '86%', '0%'])
  await expect(rowOf(page, id).getByTestId('usage-window').first()).not.toHaveClass(/opacity-45/)

  // Failing after that, read again as the browser connects anew: the last numbers, faded.
  writeQuotaScript({ [id]: { error: { kind: 'unavailable', message: 'rate limited' } } })
  const context = page.context()
  await page.close()
  const next = await context.newPage()
  await next.goto('/')
  await toggleOf(next).click()
  const windows = rowOf(next, id).getByTestId('usage-window')
  await expect(windows).toHaveCount(3)
  for (let i = 0; i < 3; i++) await expect(windows.nth(i)).toHaveClass(/opacity-45/)
  await expect(rowOf(next, id).getByTestId('usage-percent')).toHaveText(['20%', '86%', '0%'])
  const tip = await tipOn(next, windowOf(next, id, '5h'))
  await expect(tip).toContainText('rate limited')
  await expect(tip).toContainText('Updated ')
})

test('the panel moves neither the list nor the focus', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 400 })
  writeScript({ live: { prompts: [] } })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  secondFolder()
  await addAgent(page, `~/${FOLDER2}`, AGENT2)
  const id = await agentIdOf(page, AGENT)
  const id2 = await agentIdOf(page, AGENT2)
  writeQuotaScript({ [id]: { quota: CLAUDE }, [id2]: { quota: ONLY_5H } })

  // Enough conversations of the first agent for the list to scroll, in a folder of their own;
  // the second agent's goes elsewhere, so that the search keeps it off the list.
  const mine = join(work, 'usage-mine')
  const other = join(work, 'usage-other')
  mkdirSync(mine, { recursive: true })
  mkdirSync(other, { recursive: true })
  const create = async (agentId: string, cwd: string) => {
    const res = await page.request.post('/api/sessions', {
      data: { agentId, cwd, text: '' },
      headers: { 'Content-Type': 'application/json' },
      timeout: 40_000,
    })
    expect(res.ok(), await res.text()).toBe(true)
  }
  for (let i = 0; i < 14; i++) await create(id, mine)
  await expect(rowsOf(page)).toHaveCount(14)
  // On / the panel is folded to its title row: opened, to see the rows.
  await toggleOf(page).click()
  await expect(rowOf(page, id)).toHaveCount(1)
  await sidebarOf(page).getByTestId('search').fill('usage-mine')

  // A card has the focus (focusing it scrolls it into view: done first).
  const card = rowsOf(page).nth(3)
  await card.focus()
  await expect(card).toBeFocused()
  // The list's scrolling: right before the panel.
  const list = panelOf(page).locator('xpath=preceding-sibling::div[1]')
  const scrollable = await list.evaluate((el) => el.scrollHeight > el.clientHeight)
  expect(scrollable).toBe(true)
  const top = await list.evaluate((el) => {
    el.scrollTop = Math.floor((el.scrollHeight - el.clientHeight) / 2)
    return el.scrollTop
  })
  expect(top).toBeGreaterThan(0)

  // A row appears for the second agent.
  await create(id2, other)
  await expect(rowOf(page, id2).getByTestId('usage-percent')).toHaveText(['10%'])
  expect(await list.evaluate((el) => el.scrollTop)).toBe(top)
  await expect(card).toBeFocused()
  const inPanel = await panelOf(page).evaluate((el) => el.contains(document.activeElement))
  expect(inPanel).toBe(false)

  // Folding and opening, by keyboard or pointer: the list keeps its place, the title row the
  // focus.
  const toggle = toggleOf(page)
  await toggle.focus()
  const before = await list.evaluate((el) => el.scrollTop)
  expect(before).toBeGreaterThan(0)
  const steps: [() => Promise<void>, string][] = [
    [() => page.keyboard.press('Enter'), 'false'],
    [() => page.keyboard.press(' '), 'true'],
    [() => toggle.click(), 'false'],
  ]
  for (const [step, expanded] of steps) {
    await step()
    await expect(toggle).toHaveAttribute('aria-expanded', expanded)
    expect(await list.evaluate((el) => el.scrollTop)).toBe(before)
    expect(await toggle.evaluate((el) => el === document.activeElement)).toBe(true)
  }
})

test('the open panel keeps to half the sidebar', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 400 })
  writeScript({ live: { prompts: [] } })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  secondFolder()
  await addAgent(page, `~/${FOLDER2}`, AGENT2)
  const id = await agentIdOf(page, AGENT)
  const id2 = await agentIdOf(page, AGENT2)
  writeQuotaScript({ [id]: { quota: CLAUDE }, [id2]: { quota: GROUPS } })
  await newSession(page)
  await newSession(page, AGENT2)

  // Open on the second agent's conversation: both, the second marked current.
  await toggleOf(page).click()
  await expect(rowOf(page, id).getByTestId('usage-percent')).toHaveCount(3)
  await expect(rowOf(page, id2).getByTestId('usage-percent')).toHaveCount(4)
  await expect(panelOf(page).getByTestId('usage-current')).toHaveCount(1)
  await expect(rowOf(page, id2).getByTestId('usage-current')).toHaveText('Current')

  // At most half the sidebar; the rest scrolls inside, under a title row that stays.
  const panelHeight = await panelOf(page).evaluate((el) => el.getBoundingClientRect().height)
  const asideHeight = await sidebarOf(page).evaluate((el) => el.getBoundingClientRect().height)
  expect(panelHeight).toBeLessThanOrEqual(asideHeight / 2 + 1)
  const overflows = await bodyOf(page).evaluate((el) => el.scrollHeight > el.clientHeight)
  expect(overflows).toBe(true)
  const y = (await toggleOf(page).boundingBox())!.y
  await bodyOf(page).evaluate((el) => (el.scrollTop = el.scrollHeight))
  expect((await toggleOf(page).boundingBox())!.y).toBe(y)
  await expect(toggleOf(page)).toBeVisible()

  // No conversation on the address: no current one, still open.
  await page.goto('/')
  await expect(toggleOf(page)).toHaveAttribute('aria-expanded', 'true')
  await expect(rowsIn(page)).toHaveCount(2)
  await expect(panelOf(page).getByTestId('usage-current')).toHaveCount(0)
})

test('the panel stays as it was left', async ({ page }) => {
  writeScript({ live: { prompts: [] } })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const id = await agentIdOf(page, AGENT)
  writeQuotaScript({ [id]: { quota: CLAUDE } })
  await newSession(page)
  await page.goto('/')

  await toggleOf(page).click()
  await expect(toggleOf(page)).toHaveAttribute('aria-expanded', 'true')
  await page.reload()
  await expect(toggleOf(page)).toHaveAttribute('aria-expanded', 'true')
  await expect(rowOf(page, id)).toHaveCount(1)

  await toggleOf(page).click()
  await expect(toggleOf(page)).toHaveAttribute('aria-expanded', 'false')
  await page.reload()
  await expect(toggleOf(page)).toHaveAttribute('aria-expanded', 'false')
  await expect(rowsIn(page)).toHaveCount(0)
})

test('the narrowest sidebar still shows every number', async ({ page }) => {
  writeScript({ live: { prompts: [] } })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const id = await agentIdOf(page, AGENT)
  writeQuotaScript({ [id]: { quota: CLAUDE } })
  await newSession(page)
  await expect(rowOf(page, id).getByTestId('usage-percent')).toHaveText(['20%', '86%', '0%'])

  // The narrowest the handle allows (220 px).
  const resize = sidebarOf(page).getByTestId('resize')
  await resize.focus()
  await page.keyboard.press('Home')
  await expect
    .poll(() => sidebarOf(page).evaluate((el) => el.getBoundingClientRect().width))
    .toBeLessThan(230)

  const windows = rowOf(page, id).getByTestId('usage-window')
  await expect(windows).toHaveCount(3)
  for (let i = 0; i < 3; i++) {
    const win = windows.nth(i)
    const fits = await win.evaluate((el) => el.scrollWidth <= el.clientWidth)
    expect(fits).toBe(true)
    const percent = win.getByTestId('usage-percent')
    const reset = win.getByTestId('usage-reset')
    await expect(percent).toBeVisible()
    await expect(reset).toBeVisible()
    const winBox = (await win.boundingBox())!
    const percentBox = (await percent.boundingBox())!
    const resetBox = (await reset.boundingBox())!
    expect(resetBox.x + resetBox.width).toBeLessThanOrEqual(winBox.x + winBox.width + 0.5)
    expect(Math.abs(percentBox.y - resetBox.y)).toBeLessThan(2)
  }
  for (const el of [bodyOf(page), panelOf(page)]) {
    expect(await el.evaluate((e) => e.scrollWidth <= e.clientWidth)).toBe(true)
  }
})

test('the account e-mail goes under the name', async ({ page }) => {
  writeScript({ live: { prompts: [] } })
  await signIn(page)
  const width = await sidebarOf(page).evaluate((el) => el.getBoundingClientRect().width)
  secondFolder()
  // 200 characters: far wider than the sidebar.
  const email = `${'a'.repeat(188)}@example.com`
  writeFileSync(
    join(home, FOLDER2, '.claude.json'),
    JSON.stringify({ oauthAccount: { emailAddress: email } }),
  )
  await addAgent(page, `~/${FOLDER2}`, AGENT2)
  const id2 = await agentIdOf(page, AGENT2)
  writeQuotaScript({ [id2]: { quota: CLAUDE } })
  await newSession(page, AGENT2)

  const line = rowOf(page, id2).getByTestId('usage-email')
  const name = rowOf(page, id2).getByTestId('usage-name')
  /** One line, cut short. */
  const oneLine = async () => {
    const lineHeight = (await line.boundingBox())!.height
    const nameHeight = (await name.boundingBox())!.height
    expect(lineHeight).toBeLessThanOrEqual(nameHeight + 1)
    expect(await line.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true)
  }

  // Folded, on its conversation.
  await expect(line).toHaveText(email)
  await expect(line).toHaveAttribute('data-tip', email)
  await oneLine()
  await expect(await tipOn(page, line)).toContainText(email)

  // Open: the same line, and `Current` still fits the block.
  await toggleOf(page).click()
  await expect(toggleOf(page)).toHaveAttribute('aria-expanded', 'true')
  await expect(line).toHaveText(email)
  await oneLine()
  const current = rowOf(page, id2).getByTestId('usage-current')
  await expect(current).toBeVisible()
  const currentBox = (await current.boundingBox())!
  const rowBox = (await rowOf(page, id2).boundingBox())!
  expect(currentBox.x + currentBox.width).toBeLessThanOrEqual(rowBox.x + rowBox.width + 0.5)

  const after = await sidebarOf(page).evaluate((el) => el.getBoundingClientRect().width)
  expect(Math.abs(after - width)).toBeLessThanOrEqual(0.5)
})
