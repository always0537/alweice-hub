import type { BrowserContext, Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  expect,
  password,
  removeAgents,
  rowsOf,
  sidebarOf,
  signIn,
  test,
  writeScript,
} from './helpers'

// A group of real windows that was closed comes back (PRD-42 S7): the browser says when a page is
// left, closes the detached windows with the main one and opens them again by itself. That it may
// block them is not here: Playwright's Chromium never does.
const AGENT = 'e2e restore'
const updatedAt = Math.floor(Date.now() / 1000) + 3600
const EXISTING = ['Alpha', 'Beta', 'Gamma', 'Delta', 'Epsilon'].map((title, i) => ({
  agentSessionId: `${String(i + 1).repeat(8)}-3333-4333-8333-333333333333`,
  title,
  updatedAt,
}))

test.beforeEach(() => writeScript({ existing: EXISTING }))
test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const tabsOf = (page: Page) => page.getByTestId('tab-title')
const tabOf = (page: Page, title: string) => page.getByTestId('tab').filter({ hasText: title })
const partsOf = (page: Page) => page.locator('[data-part-box]')
const lockedIn = (page: Page) => page.getByText('Alweice Hub is locked')

/** Signs in and adds the conversations, each of which opens as a tab. */
async function mainWindow(page: Page, titles: string[]) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  for (const title of titles) await addExisting(page, title)
  await expect(tabsOf(page)).toHaveText(titles)
}

async function toNewWindow(page: Page, title: string): Promise<Page> {
  const popup = page.waitForEvent('popup')
  await tabOf(page, title).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Move to new window' }).click()
  const opened = await popup
  await expect(tabsOf(opened)).toHaveText([title])
  await expect(tabOf(page, title)).toHaveCount(0)
  return opened
}

/** Drags the tab to the right of the only part. */
async function splitWith(page: Page, title: string) {
  const area = (await page.locator('[data-part-content]').boundingBox())!
  await tabOf(page, title).hover()
  await page.mouse.down()
  const y = area.y + area.height / 2
  await page.mouse.move(area.x + area.width / 2, y, { steps: 5 })
  await page.mouse.move(area.x + area.width * 0.9, y, { steps: 5 })
  await expect(page.getByTestId('drop-mark')).toBeVisible()
  await page.mouse.up()
  await expect(partsOf(page)).toHaveCount(2)
}

/** The titles in each part, in the order the parts were made. */
const expectParts = async (page: Page, ...parts: string[][]) => {
  await expect(partsOf(page)).toHaveCount(parts.length)
  for (const [i, titles] of parts.entries()) {
    await expect(partsOf(page).nth(i).getByTestId('tab-title')).toHaveText(titles)
  }
}

const recordsIn = (page: Page) =>
  page.evaluate(() => Object.keys(localStorage).filter((k) => k.startsWith('alweice-hub-win.')))

/** Closes the main window, and waits until the detached ones closed with it. */
async function closeGroup(context: BrowserContext, main: Page) {
  await main.close()
  await expect.poll(() => context.pages().length, { timeout: 5000 }).toBe(0)
}

async function unlock(page: Page) {
  await page.getByTestId('lock-password').fill(password)
  await page.getByTestId('lock-unlock').click()
}

test('the next day the group closed last is there again, but not a window closed before', async ({
  page,
  context,
}) => {
  await mainWindow(page, ['Alpha', 'Beta', 'Gamma', 'Delta', 'Epsilon'])
  const closedBefore = await toNewWindow(page, 'Epsilon')
  const one = await toNewWindow(page, 'Beta')
  const gamma = await rowsOf(page).filter({ hasText: 'Gamma' }).getAttribute('href')
  await page.getByTestId('tab-close').nth(1).click()
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Delta'])
  await one.goto(gamma!)
  await expect(tabsOf(one)).toHaveText(['Beta', 'Gamma'])
  await splitWith(one, 'Gamma')
  await splitWith(page, 'Delta')

  await expect.poll(() => recordsIn(page)).toHaveLength(3)
  await closedBefore.close()
  // The main window clears its record away a few seconds later (life.ts).
  await expect.poll(() => recordsIn(page), { timeout: 10_000 }).toHaveLength(2)
  await closeGroup(context, page)

  const again = await context.newPage()
  const popup = again.waitForEvent('popup')
  await again.goto('/')
  await expectParts(again, ['Alpha'], ['Delta'])
  const back = await popup
  await expectParts(back, ['Beta'], ['Gamma'])
  await expect(sidebarOf(back)).toHaveCount(0)
  // That no other one opens shows only by waiting: they all open in the same moment.
  await again.waitForTimeout(1000)
  expect(context.pages()).toHaveLength(2)
})

test('locked, only the main window is there until it is unlocked; signed out, none comes back', async ({
  page,
  context,
}) => {
  await mainWindow(page, ['Alpha', 'Beta', 'Delta'])
  const one = await toNewWindow(page, 'Beta')
  await splitWith(page, 'Delta')

  await sidebarOf(page).getByTestId('lock-now').click()
  for (const w of [page, one]) {
    await expect(lockedIn(w)).toBeVisible()
    await expect(tabsOf(w)).toHaveCount(0)
  }
  await unlock(one)
  await expectParts(page, ['Alpha'], ['Delta'])
  await expectParts(one, ['Beta'])

  await sidebarOf(page).getByTestId('lock-now').click()
  await expect(lockedIn(one)).toBeVisible()
  await closeGroup(context, page)
  const again = await context.newPage()
  await again.goto('/')
  await expect(lockedIn(again)).toBeVisible()
  // Longer than the windows are asked whether they are open (restore.ts).
  await again.waitForTimeout(2000)
  expect(context.pages()).toHaveLength(1)
  const popup = again.waitForEvent('popup')
  await unlock(again)
  await expectParts(again, ['Alpha'], ['Delta'])
  const back = await popup
  await expectParts(back, ['Beta'])

  const closed = back.waitForEvent('close')
  await sidebarOf(again).getByTestId('sign-out').click()
  await closed
  await expect(again).toHaveURL(/\/login$/)
  expect(await recordsIn(again)).toEqual([])
  await signIn(again)
  await expect(rowsOf(again).filter({ hasText: 'Alpha' })).toBeVisible()
  // That nothing comes back shows only by waiting, again for longer than the windows are asked.
  await again.waitForTimeout(2000)
  await expect(tabsOf(again)).toHaveCount(0)
  expect(context.pages()).toHaveLength(1)
})
