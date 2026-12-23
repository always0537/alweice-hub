import { rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { BrowserContext, Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  coreUrl,
  expect,
  removeAgents,
  rowsOf,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

// A tab moved between real windows (PRD-42 S6a): the browser opens and closes them, and the text, its
// place and what is unsaved go by way of a real BroadcastChannel and IndexedDB. Dragging from one
// window to another is not here: Playwright's mouse stays in one page.
const AGENT = 'e2e move'
const updatedAt = Math.floor(Date.now() / 1000) + 3600
const EXISTING = [
  { agentSessionId: 'aaaaaaaa-2222-4222-8222-222222222222', title: 'Alpha', updatedAt },
  { agentSessionId: 'bbbbbbbb-2222-4222-8222-222222222222', title: 'Beta', updatedAt },
]
const NAME = 'windows-move-e2e.txt'
const FILE = join(work, NAME)

test.beforeEach(() => {
  const items = [{ type: 'user', text: 'From before.' }]
  writeScript({
    existing: EXISTING,
    history: Object.fromEntries(
      EXISTING.map(({ agentSessionId, title }) => [agentSessionId, { items, title, updatedAt }]),
    ),
  })
  writeFileSync(FILE, Array.from({ length: 400 }, (_, i) => `line ${i + 1}\n`).join(''))
})
test.afterEach(async () => {
  writeScript({})
  rmSync(FILE, { force: true })
  await removeAgents((name) => name === AGENT)
})

const tabsOf = (page: Page) => page.getByTestId('tab-title')
const tab = (page: Page, title: string) => page.getByTestId('tab').filter({ hasText: title })
const inputOf = (page: Page) => page.getByTestId('chat-input')
const editorOf = (page: Page) => page.getByTestId('text-editor').locator('.cm-content')
const scrollerOf = (page: Page) => page.getByTestId('text-editor').locator('.cm-scroller')

/** Signs in and adds the two conversations, each of which opens as a tab. */
async function mainWindow(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  for (const { title } of EXISTING) await addExisting(page, title)
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Beta'])
}
/** Until then an added conversation has nothing to type into. */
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

/** Goes to the file by its address, as a link to it does. */
async function goToFile(page: Page) {
  const res = await page.request.post('/api/files/link', {
    data: { machine: 'local', path: FILE },
    headers: { Origin: coreUrl, 'Content-Type': 'application/json' },
  })
  expect(res.ok(), `${res.status()} ${await res.text()}`).toBe(true)
  const { code } = (await res.json()) as { code: string }
  await page.goto(`/files/${code}`)
  await expect(editorOf(page)).toContainText('line 1')
}
/** Nothing can be saved, in any window. */
const refuseSaves = (context: BrowserContext) =>
  context.route('**/api/files/edit', (route) =>
    route.request().method() === 'PUT'
      ? route.fulfill({ status: 507, json: { error: { code: 'DISK_FULL', message: 'full' } } })
      : route.fallback(),
  )
async function typeAtStart(page: Page, text: string) {
  await editorOf(page).focus()
  await page.keyboard.press('ControlOrMeta+Home')
  await page.keyboard.type(text)
  await expect(page.getByTestId('edit-status')).toHaveText('Not saved')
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

test('a file moved there and back keeps its words, its place and what can be undone', async ({
  page,
  context,
}) => {
  await refuseSaves(context)
  await mainWindow(page)
  await goToFile(page)

  /** Types `word` in `from`, scrolls to the middle and moves the file; it is all there in the other. */
  async function moves(from: Page, word: string, move: () => Promise<Page>): Promise<Page> {
    await typeAtStart(from, word)
    const top = await scrollerOf(from).evaluate((el) => (el.scrollTop = Math.round(el.scrollHeight / 2)))
    expect(top).toBeGreaterThan(1000)
    const to = await move()
    // That it cannot be saved is found out again there: the text stays where it is on the page as the
    // bar that says so comes above it, and so is scrolled by its height.
    await expect(to.getByTestId('edit-bar')).toBeVisible()
    const bar = (await to.getByTestId('edit-bar').boundingBox())!.height
    await expect
      .poll(async () => Math.abs((await scrollerOf(to).evaluate((el) => el.scrollTop)) - top))
      .toBeLessThanOrEqual(bar + 2)
    await editorOf(to).focus()
    await to.keyboard.press('ControlOrMeta+Home')
    const first = editorOf(to).locator('.cm-line').first()
    await expect(first).toHaveText(`${word}line 1`)
    await to.keyboard.press('ControlOrMeta+z')
    await expect(first).toHaveText('line 1')
    return to
  }
  const one = await moves(page, 'there ', () => toNewWindow(context, page, NAME))
  await expect(tabsOf(one)).toHaveText([NAME])
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Beta'])

  const closed = one.waitForEvent('close')
  await moves(one, 'back ', async () => {
    await pick(one, NAME, 'Move to main window')
    return page
  })
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Beta', NAME])
  await closed
})

test('a detached window that is closed leaves its words for the main one', async ({
  page,
  context,
}) => {
  await refuseSaves(context)
  await mainWindow(page)
  const one = await toNewWindow(context, page, 'Beta')
  await resume(one)
  await inputOf(one).fill('not sent yet')
  await goToFile(one)
  await expect(tabsOf(one)).toHaveText(['Beta', NAME])
  await typeAtStart(one, 'unsaved ')
  await one.close()

  await expect(tabsOf(page)).toHaveText(['Alpha'])
  await rowsOf(page).filter({ hasText: 'Beta' }).click()
  await expect(inputOf(page)).toHaveValue('not sent yet')
  await goToFile(page)
  await expect(editorOf(page).locator('.cm-line').first()).toHaveText('unsaved line 1')
  await expect(tabsOf(page)).toHaveText(['Alpha', 'Beta', NAME])
})
