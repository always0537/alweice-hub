import type { BrowserContext, Page } from '@playwright/test'
import { addAgent, addExisting, expect, removeAgents, signIn, test, writeScript } from './helpers'

// Dragging from one window to another is not here: Playwright's mouse stays in one page.
const AGENT = 'e2e move'
const updatedAt = Math.floor(Date.now() / 1000) + 3600
const EXISTING = [
  { agentSessionId: 'aaaaaaaa-2222-4222-8222-222222222222', title: 'Alpha', updatedAt },
  { agentSessionId: 'bbbbbbbb-2222-4222-8222-222222222222', title: 'Beta', updatedAt },
]

test.beforeEach(() => {
  const items = [{ type: 'user', text: 'From before.' }]
  writeScript({
    existing: EXISTING,
    history: Object.fromEntries(
      EXISTING.map(({ agentSessionId, title }) => [agentSessionId, { items, title, updatedAt }]),
    ),
  })
})
test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const tabsOf = (page: Page) => page.getByTestId('tab-title')
const tab = (page: Page, title: string) => page.getByTestId('tab').filter({ hasText: title })
const inputOf = (page: Page) => page.getByTestId('chat-input')

async function mainWindow(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  for (const { title } of EXISTING) await addExisting(page, title)
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Beta'])
}
async function resume(page: Page) {
  await page.getByTestId('resume').click()
  await expect(inputOf(page)).toBeVisible()
}

async function pick(page: Page, title: string, item: string) {
  await tab(page, title).click({ button: 'right' })
  await page.getByRole('menuitem', { name: item }).click()
}
async function toNewWindow(context: BrowserContext, page: Page, title: string): Promise<Page> {
  const opened = context.waitForEvent('page')
  await pick(page, title, 'Move to new window')
  return opened
}

test('a conversation moved to a new window is only there, with what was not sent', async ({
  page,
  context,
}) => {
  await mainWindow(page)
  await resume(page)
  await inputOf(page).fill('not sent yet')
  const one = await toNewWindow(context, page, 'Beta')
  await expect(tabsOf(one)).toHaveText(['Beta'])
  await expect(tabsOf(page)).toHaveText(['Alpha'])
  for (let loads = 0; loads < 2; loads++) {
    await expect(inputOf(one)).toHaveValue('not sent yet')
    for (const name of ['sidebar', 'right-panel', 'show-sidebar', 'files-button']) {
      await expect(one.getByTestId(name)).toHaveCount(0)
    }
    if (loads === 0) await one.reload()
    await expect(tabsOf(one)).toHaveText(['Beta'])
  }
  await expect(tabsOf(page)).toHaveText(['Alpha'])
})
