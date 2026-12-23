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
  { agentSessionId: 'dddddddd-1111-4111-8111-111111111111', title: 'Delta', updatedAt },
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
  for (const title of ['Alpha', 'Beta', 'Gamma']) await addExisting(page, title)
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

/** A detached window of `page`'s group, at the address of its current tab `title`, which goes there. */
async function detach(page: Page, id: string, title: string): Promise<Page> {
  const popup = page.waitForEvent('popup')
  const before = page.url()
  await page.evaluate((id) => {
    const group = window.name.split('.')[1]
    window.open(location.pathname, `alweice.${group}.${id}`, 'popup')
  }, id)
  const opened = await popup
  await expect(tabsOf(opened)).toHaveText([title])
  await expect(page).not.toHaveURL(before)
  return opened
}

test('detached windows close with their main window, not when it loads again', async ({ page }) => {
  await mainWindow(page)
  await addExisting(page, 'Delta')
  const [one, two, three] = [
    await detach(page, '1'.repeat(32), 'Delta'),
    await detach(page, '2'.repeat(32), 'Gamma'),
    await detach(page, '3'.repeat(32), 'Beta'),
  ]
  await page.reload()
  await expect(tabsOf(page)).toHaveText(['Alpha'])
  // That nothing closes shows only by waiting, and a real browser's clock cannot be moved: longer
  // than a detached window takes to notice (life.ts).
  await page.waitForTimeout(5000)
  expect([one, two, three].map((w) => w.isClosed())).toEqual([false, false, false])

  await three.close()
  // A detached window that loaded again still knows its main window.
  await two.reload()
  await expect(tabsOf(two)).toHaveText(['Gamma'])
  await expect(tabsOf(one)).toHaveText(['Delta'])

  await page.close()
  await expect.poll(() => [one, two].map((w) => w.isClosed()), { timeout: 5000 }).toEqual([true, true])
})
