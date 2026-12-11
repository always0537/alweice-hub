import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, test, type Page } from '@playwright/test'
import {
  addAgent,
  agentIdOf,
  home,
  openNewConversation,
  removeAgents,
  rowsOf,
  sidebarOf,
  signIn,
  work,
  writeQuotaScript,
  writeScript,
} from './helpers'

// The agents' quota above the sidebar's footer (PRD-17), against the core's quota script and
// session script (see helpers.ts). Each test leaves without its agents, with both scripts empty
// and without the second config folder it makes.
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

/**
 * Widens the sidebar all the way (480 px), with its handle's End: three windows on a line do
 * not fit the first width. Leaves the focus where it was.
 */
async function widen(page: Page) {
  const resize = sidebarOf(page).getByTestId('resize')
  await resize.focus()
  await page.keyboard.press('End')
  await resize.evaluate((el) => (el as HTMLElement).blur())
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
  await widen(page)
  const id = await agentIdOf(page, AGENT)
  writeQuotaScript({ [id]: { quota: CLAUDE } })

  // No conversation of the agent yet: no panel.
  await expect(sidebarOf(page).getByTestId('agent-settings')).toBeVisible()
  await expect(panelOf(page)).toHaveCount(0)

  // A conversation: its row, read as soon as it appears.
  const first = await newSession(page)
  const row = rowOf(page, id)
  await expect(row.getByTestId('usage-name')).toHaveText(AGENT)
  await expect(row.getByTestId('usage-window-label')).toHaveText(['5h', '7d', 'Fable'])
  await expect(row.getByTestId('usage-percent')).toHaveText(['20%', '86%', '0%'])
  await expect(windowOf(page, id, '5h').getByTestId('usage-reset')).toHaveText(/^3h [01]m$/)
  await expect(windowOf(page, id, '7d').getByTestId('usage-reset')).toHaveText(/^4d 20h$/)
  await expect(windowOf(page, id, '7d')).toHaveClass(/text-caution/)

  // Right above the footer, outside the list's scrolling.
  const place = await panelOf(page).evaluate((el) => ({
    inScroll: el.closest('.overflow-y-auto') !== null,
    footerNext: el.nextElementSibling?.querySelector('[data-test=agent-settings]') !== null,
  }))
  expect(place).toEqual({ inScroll: false, footerNext: true })
  const panelBox = (await panelOf(page).boundingBox())!
  const footerBox = (await sidebarOf(page).getByTestId('agent-settings').boundingBox())!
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

  // Narrow: every window keeps only its name and ring, the rest on hover.
  const resize = sidebarOf(page).getByTestId('resize')
  await resize.focus()
  await page.keyboard.press('Home')
  await expect(panelOf(page)).toHaveAttribute('data-compact', 'true')
  await expect(row.getByTestId('usage-percent')).toHaveCount(0)
  await expect(row.getByTestId('usage-reset')).toHaveCount(0)
  await expect(row.getByTestId('usage-window-label')).toHaveText(['5h', '7d', 'Fable'])
  await expect(row.getByTestId('usage-ring')).toHaveCount(3)
  // The handle's own hover would show while it keeps the focus.
  await resize.evaluate((el) => (el as HTMLElement).blur())
  const tip = await tipOn(page, windowOf(page, id, '7d'))
  await expect(tip).toContainText('86%')
  await expect(tip).toContainText('4d 20h')
  await resize.focus()
  await page.keyboard.press('End')
  await expect(panelOf(page)).toHaveAttribute('data-compact', 'false')
  await expect(row.getByTestId('usage-percent')).toHaveText(['42%', '86%', '0%'])

  // The whole panel folds at once, the short row too.
  secondFolder()
  await addAgent(page, `~/${FOLDER2}`, AGENT2)
  const id2 = await agentIdOf(page, AGENT2)
  writeQuotaScript({ [id]: { quota: CLAUDE }, [id2]: { quota: ONLY_5H } })
  const second = await newSession(page, AGENT2)
  const row2 = rowOf(page, id2)
  await expect(row2.getByTestId('usage-percent')).toHaveText(['10%'])
  await resize.focus()
  await page.keyboard.press('Home')
  await expect(panelOf(page)).toHaveAttribute('data-compact', 'true')
  await expect(row.getByTestId('usage-percent')).toHaveCount(0)
  await expect(row2.getByTestId('usage-percent')).toHaveCount(0)
  await expect(row2.getByTestId('usage-ring')).toHaveCount(1)
  await resize.focus()
  await page.keyboard.press('End')
  await expect(panelOf(page)).toHaveAttribute('data-compact', 'false')
  await expect(row.getByTestId('usage-percent')).toHaveCount(3)
  await expect(row2.getByTestId('usage-percent')).toHaveCount(1)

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
  await widen(page)
  const id = await agentIdOf(page, AGENT)

  // Never read: the short word, why on hover.
  writeQuotaScript({ [id]: { error: { kind: 'not_signed_in' } } })
  const first = await newSession(page)
  const short = rowOf(page, id).getByTestId('usage-short')
  await expect(short).toHaveText('Not signed in')
  await expect(short).toHaveClass(/text-rail-faint/)
  await expect(await tipOn(page, short)).toContainText('to sign in')

  // Read: the numbers.
  writeQuotaScript({ [id]: { quota: CLAUDE } })
  await deleteSession(page, first)
  await expect(panelOf(page)).toHaveCount(0)
  await newSession(page)
  await expect(rowOf(page, id).getByTestId('usage-percent')).toHaveText(['20%', '86%', '0%'])
  await expect(rowOf(page, id).getByTestId('usage-ring').first()).not.toHaveClass(/opacity-40/)

  // Failing after that, read again as the browser connects anew: the last numbers, faded.
  writeQuotaScript({ [id]: { error: { kind: 'unavailable', message: 'rate limited' } } })
  const context = page.context()
  await page.close()
  const next = await context.newPage()
  await next.goto('/')
  await widen(next)
  const rings = rowOf(next, id).getByTestId('usage-ring')
  await expect(rings).toHaveCount(3)
  for (let i = 0; i < 3; i++) await expect(rings.nth(i)).toHaveClass(/opacity-40/)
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
  await widen(page)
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
})
