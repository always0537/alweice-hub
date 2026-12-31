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

const AGENT = 'e2e usage'
const AGENT2 = 'e2e usage two'
const FOLDER2 = '.claude-e2e2'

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
const rowsIn = (page: Page) => panelOf(page).getByTestId('usage-row')
const rowOf = (page: Page, agentId: string) =>
  panelOf(page).locator(`[data-test=usage-row][data-agent="${agentId}"]`)
const windowOf = (page: Page, agentId: string, id: string) =>
  rowOf(page, agentId).locator(`[data-test=usage-window][data-window="${id}"]`)

function secondFolder() {
  mkdirSync(join(home, FOLDER2), { recursive: true })
  writeFileSync(join(home, FOLDER2, '.credentials.json'), '{}')
}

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

async function deleteSession(page: Page, id: string) {
  const card = rowsOf(page).and(page.locator(`[href="/sessions/${id}"]`))
  await card.hover()
  await card.locator('..').getByTestId('delete-session').click()
  await page.getByTestId('confirm-remove-session').click()
  await expect(card).toHaveCount(0)
}

test('usage rows follow the conversations', async ({ page }) => {
  writeScript({
    live: { prompts: [{ steps: [quotaStep([window5h(4200)]), done] }] },
  })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const id = await agentIdOf(page, AGENT)
  writeQuotaScript({ [id]: { quota: CLAUDE } })

  await expect(sidebarOf(page).getByTestId('settings')).toBeVisible()
  await expect(panelOf(page)).toHaveCount(0)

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

  const place = await panelOf(page).evaluate((el) => ({
    inScroll: el.closest('.overflow-y-auto') !== null,
    footerNext: el.nextElementSibling?.querySelector('[data-test=settings]') !== null,
  }))
  expect(place).toEqual({ inScroll: false, footerNext: true })
  const panelBox = (await panelOf(page).boundingBox())!
  const footerBox = (await sidebarOf(page).getByTestId('settings').boundingBox())!
  expect(panelBox.y + panelBox.height).toBeLessThanOrEqual(footerBox.y)
  expect(footerBox.y - (panelBox.y + panelBox.height)).toBeLessThan(16)

  await sidebarOf(page).getByTestId('search').fill('nothing like it')
  await expect(sidebarOf(page).getByTestId('no-matching')).toBeVisible()
  await expect(row).toHaveCount(1)
  await sidebarOf(page).getByTestId('search').fill('')

  await page.getByTestId('chat-input').fill('Look around')
  await page.getByTestId('chat-input').press('Enter')
  await expect(windowOf(page, id, '5h').getByTestId('usage-percent')).toHaveText('42%')
  await expect(windowOf(page, id, '7d').getByTestId('usage-percent')).toHaveText('86%')
  await expect(windowOf(page, id, 'model:Fable').getByTestId('usage-percent')).toHaveText('0%')

  secondFolder()
  await addAgent(page, `~/${FOLDER2}`, AGENT2)
  const id2 = await agentIdOf(page, AGENT2)
  writeQuotaScript({ [id]: { quota: CLAUDE }, [id2]: { quota: ONLY_5H } })
  const second = await newSession(page, AGENT2)
  const row2 = rowOf(page, id2)
  await expect(rowsIn(page)).toHaveCount(1)
  await expect(row2.getByTestId('usage-percent')).toHaveText(['10%'])

  await rowsOf(page).and(page.locator(`[href="/sessions/${first}"]`)).click()
  await expect(page).toHaveURL(new RegExp(`/sessions/${first}$`))
  await expect(rowsIn(page)).toHaveCount(1)
  await expect(row).toHaveCount(1)

  await page.goto('/')
  await expect(toggleOf(page)).toBeVisible()
  await expect(rowsIn(page)).toHaveCount(0)
  await page.goto('/sessions/nope')
  await expect(page).toHaveURL(new RegExp(`/sessions/${second}$`))
  await expect(toggleOf(page)).toBeVisible()
  await expect(rowsIn(page)).toHaveCount(1)
  await expect(row2).toHaveCount(1)

  await page.goto('/')
  await toggleOf(page).click()
  await expect(rowsIn(page)).toHaveCount(2)

  await deleteSession(page, first)
  await expect(row).toHaveCount(0)
  await expect(row2).toHaveCount(1)
  await deleteSession(page, second)
  await expect(panelOf(page)).toHaveCount(0)
})
