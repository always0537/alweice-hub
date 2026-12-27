import { expect, type Page } from '@playwright/test'
import {
  addAgent,
  callsIn,
  freshLog,
  lastFolderFilledIn,
  openNewConversation,
  removeAgents,
  rowsOf,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

// Going back to an earlier conversation with `/resume` (PRD-48), from the field to the core's
// script driver and back (see helpers.ts), and how the list lies on a real page. The test leaves
// without its agent and with the script empty.
const AGENT = 'e2e resume command'

const idOf = (n: number) => `${String(n).padStart(8, '0')}-aaaa-4aaa-8aaa-aaaaaaaaaaaa`
const COUNT = 30
const LAST = COUNT - 1
const SEARCHED = 12
const LONG = 3
const titles = Array.from({ length: COUNT }, (_, n) => `Earlier number ${n}`)
titles[LONG] = `A long title ${'that goes on '.repeat(20)}${'x'.repeat(200)}`
const newest = Math.floor(Date.now() / 1000)

const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const done = { type: 'turn_ended', data: { reason: 'done' } }
const historyOf = (n: number) => ({
  items: [
    { type: 'user', text: `Question ${n}` },
    { type: 'assistant', text: `Old answer ${n}`, messageId: `h${n}` },
  ],
  title: titles[n],
  updatedAt: newest - n * 60,
})

const contentOf = (page: Page) => page.getByTestId('content')
const inputOf = (page: Page) => page.getByTestId('chat-input')
const menuOf = (page: Page) => page.getByTestId('earlier-menu')
const optionsOf = (page: Page) => menuOf(page).getByTestId('earlier-option')

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

/** The list is inside the page, no wider than it may be, and its last row can be reached. */
async function fitsAt(page: Page, width: number) {
  await page.setViewportSize({ width, height: 720 })
  await inputOf(page).fill('/resume')
  await expect(optionsOf(page)).toHaveCount(COUNT)
  await expect(menuOf(page)).toBeInViewport({ ratio: 1 })
  expect(await menuOf(page).evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true)
  const title = optionsOf(page).nth(LONG).getByTestId('earlier-title')
  expect(await title.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true)

  const last = optionsOf(page).nth(LAST)
  await expect(last).not.toBeInViewport()
  await inputOf(page).press('ArrowUp')
  await expect(last).toHaveAttribute('aria-selected', 'true')
  await expect(last).toBeInViewport({ ratio: 1 })
  // Nothing lies over it: a click would land on it.
  await last.click({ trial: true })
}

test('/resume goes back to earlier conversations, an empty one giving way', async ({ page }) => {
  const log = freshLog('resume-command')
  writeScript({
    log,
    existing: titles.map((title, n) => ({
      agentSessionId: idOf(n),
      title,
      updatedAt: newest - n * 60,
    })),
    history: { [idOf(LAST)]: historyOf(LAST), [idOf(SEARCHED)]: historyOf(SEARCHED) },
    // Long enough to see that it is being resumed.
    live: { start: { delayMs: 500 }, prompts: [{ steps: [text('m1', 'A new answer.'), done] }] },
  })
  const resumed = () =>
    callsIn(log)
      .filter((c) => c.call === 'start' && c.resume !== null)
      .map((c) => c.resume)
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const dialog = await openNewConversation(page)
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(inputOf(page)).toBeVisible()
  await expect(rowsOf(page)).toHaveCount(1)

  await fitsAt(page, 320)
  await inputOf(page).fill('')
  await fitsAt(page, 1280)

  // From the empty one, with a click.
  await optionsOf(page).nth(LAST).click()
  await expect(page.getByTestId('resuming')).toBeVisible()
  await expect(contentOf(page).getByText(`Old answer ${LAST}`)).toBeVisible()
  await expect(rowsOf(page)).toHaveCount(1)
  await expect(rowsOf(page)).toContainText(titles[LAST]!)
  await inputOf(page).fill('Go on')
  await inputOf(page).press('Enter')
  await expect(contentOf(page).getByText('A new answer.')).toBeVisible()
  expect(resumed()).toEqual([idOf(LAST)])

  // From one with content, found by its name: both stay.
  await inputOf(page).fill(`/resume NUMBER ${SEARCHED}`)
  await expect(optionsOf(page)).toHaveCount(1)
  await inputOf(page).press('Enter')
  await expect(contentOf(page).getByText(`Old answer ${SEARCHED}`)).toBeVisible()
  await expect(inputOf(page)).toBeVisible()
  await expect(rowsOf(page)).toHaveCount(2)
  await expect(rowsOf(page).filter({ hasText: titles[LAST]! })).toHaveCount(1)
  expect(resumed()).toEqual([idOf(LAST), idOf(SEARCHED)])
})
