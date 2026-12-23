import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { BrowserContext, Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  expect,
  removeAgents,
  rowsOf,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

// A tab asked for in one real window and open in another (PRD-42 S6b): the browser finds the window
// by its name, and has a history of its own. A headless one does not tell which window is in front:
// that the other one goes to the tab, and none opens here, stands for it.
const AGENT = 'e2e find window'
const updatedAt = Math.floor(Date.now() / 1000) + 3600
const EXISTING = [
  { agentSessionId: 'aaaaaaaa-3333-4333-8333-333333333333', title: 'Alpha', updatedAt },
  { agentSessionId: 'bbbbbbbb-3333-4333-8333-333333333333', title: 'Beta', updatedAt },
  { agentSessionId: 'cccccccc-3333-4333-8333-333333333333', title: 'Gamma', updatedAt },
]
const DIR = join(work, 'windows-find-e2e')

test.beforeEach(() => {
  mkdirSync(join(DIR, 'docs'), { recursive: true })
  writeFileSync(join(DIR, 'a.txt'), 'one\ntwo\n')
  const items = [
    { type: 'user', text: 'Where is it?' },
    { type: 'assistant', text: 'In `windows-find-e2e/a.txt` and `windows-find-e2e/docs/`.' },
  ]
  writeScript({
    existing: EXISTING,
    history: Object.fromEntries(
      EXISTING.map(({ agentSessionId, title }) => [agentSessionId, { items, title, updatedAt }]),
    ),
  })
})
test.afterEach(async () => {
  rmSync(DIR, { recursive: true, force: true })
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const tabsOf = (page: Page) => page.getByTestId('tab-title')
const tab = (page: Page, title: string) => page.getByTestId('tab').filter({ hasText: title })
const row = (page: Page, title: string) => rowsOf(page).filter({ hasText: title })
const link = (page: Page, path: string) => page.locator('code.path-link', { hasText: path })
const expectCurrent = (page: Page, title: string) =>
  expect(tab(page, title)).toHaveAttribute('aria-current', 'page')

/** Signs in and adds the three conversations, each of which opens as a tab. */
async function mainWindow(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  for (const { title } of EXISTING) await addExisting(page, title)
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Beta', 'Gamma'])
}
async function toNewWindow(context: BrowserContext, page: Page, title: string): Promise<Page> {
  const opened = context.waitForEvent('page')
  await tab(page, title).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Move to new window' }).click()
  const one = await opened
  await expect(tabsOf(one)).toHaveText([title])
  await expect(tabsOf(page)).not.toContainText([title])
  return one
}

test('what is open in another window is gone to there; a file opens where it is clicked, a folder in the main window', async ({
  page,
  context,
}) => {
  await mainWindow(page)
  const one = await toNewWindow(context, page, 'Beta')

  await link(one, 'a.txt').click()
  await expect(tabsOf(one)).toHaveText(['Beta', 'a.txt'])
  await expectCurrent(one, 'a.txt')
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Gamma'])

  await row(page, 'Beta').click()
  await expectCurrent(one, 'Beta')
  await expect(tabsOf(one)).toHaveText(['Beta', 'a.txt'])
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Gamma'])
  await expectCurrent(page, 'Gamma')

  // The files panel is closed until then: it opens with the main list and the new one.
  await expect(page.getByTestId('file-pane')).toHaveCount(0)
  await link(one, 'docs/').click()
  await expect(page.getByTestId('file-pane')).toHaveCount(2)
  await expect(one.getByTestId('file-pane')).toHaveCount(0)
})

test('going back steps over a tab that was moved; another main window opens it for itself', async ({
  page,
  context,
}) => {
  await mainWindow(page)
  const one = await toNewWindow(context, page, 'Beta')
  await expectCurrent(page, 'Gamma')

  await page.evaluate(() => history.back())
  await expectCurrent(page, 'Alpha')
  await page.evaluate(() => history.forward())
  await expectCurrent(page, 'Gamma')
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Gamma'])
  await expect(tabsOf(one)).toHaveText(['Beta'])

  const second = await context.newPage()
  await second.goto('/')
  await row(second, 'Beta').click()
  await expect(tabsOf(second)).toHaveText(['Beta'])
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Gamma'])
  await expectCurrent(page, 'Gamma')
  await expect(tabsOf(one)).toHaveText(['Beta'])
})
