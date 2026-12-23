import type { Page } from '@playwright/test'
import { addAgent, addExisting, expect, removeAgents, signIn, test, writeScript } from './helpers'

// Several Hub windows of one browser (PRD-42), with what only a real one has: the copy of
// `sessionStorage`, windows that close each other, and pages that load again.
const AGENT = 'e2e windows'
const updatedAt = Math.floor(Date.now() / 1000) + 3600
const EXISTING = [
  { agentSessionId: 'aaaaaaaa-1111-4111-8111-111111111111', title: 'Alpha', updatedAt },
  { agentSessionId: 'bbbbbbbb-1111-4111-8111-111111111111', title: 'Beta', updatedAt },
  { agentSessionId: 'cccccccc-1111-4111-8111-111111111111', title: 'Gamma', updatedAt },
]

test.beforeEach(() => writeScript({ existing: EXISTING }))
test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const tabsOf = (page: Page) => page.getByTestId('tab-title')

/** Signs in and adds the three conversations, each of which opens as a tab. */
async function mainWindow(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  for (const { title } of EXISTING) await addExisting(page, title)
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Beta', 'Gamma'])
}

test('another main window starts without tabs, and each keeps its own', async ({ page, context }) => {
  await mainWindow(page)
  await page.getByTestId('tab-close').last().click()
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Beta'])
  const second = await context.newPage()
  await second.goto('/')
  await expect(second.getByTestId('session').filter({ hasText: 'Gamma' })).toBeVisible()
  await expect(tabsOf(second)).toHaveCount(0)

  await second.getByTestId('session').filter({ hasText: 'Gamma' }).click()
  await expect(tabsOf(second)).toHaveText(['Gamma'])
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Beta'])
  await page.reload()
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Beta'])
  await second.reload()
  await expect(tabsOf(second)).toHaveText(['Gamma'])

  await page.close()
  await second.reload()
  await expect(tabsOf(second)).toHaveText(['Gamma'])
})
