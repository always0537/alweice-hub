import { expect, type Page } from '@playwright/test'
import { addAgent, addExisting, freshLog, removeAgents, signIn, test, writeScript } from './helpers'

// A long conversation is drawn from its last part, more is drawn above as the reader scrolls up
// without moving their place, and find reaches what is not drawn yet (PRD-14), against the core's
// script driver (see helpers.ts). Each test leaves without its agent and with the script empty.
const AGENT = 'e2e long'
const S_LONG = 'ffffffff-ffff-4fff-8fff-ffffffffffff'
const later = Math.floor(Date.now() / 1000) + 3600
const TURNS = 200
/** Turns of a question and an answer; the first question and two more carry "needle". */
const items = Array.from({ length: TURNS }, (_, n) => [
  {
    type: 'user',
    text:
      n === 0 ? 'question 0 needle platypus' : n === 2 || n === 4 ? `question ${n} needle` : `question ${n}`,
  },
  { type: 'assistant', text: `answer ${n}`, messageId: `m${n}` },
]).flat()
const script = (log: string) => ({
  log,
  existing: [{ agentSessionId: S_LONG, title: 'Long one', updatedAt: later }],
  history: { [S_LONG]: { items, title: 'Long one', updatedAt: later } },
})
const contentOf = (page: Page) => page.getByTestId('content')
const scrollerOf = (page: Page) => page.getByTestId('scroller')
const turnsOf = (page: Page) => contentOf(page).locator('[data-test=turn]')
const barOf = (page: Page) => page.getByTestId('find-bar')
const countOf = (page: Page) => page.getByTestId('find-count')

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

async function find(page: Page, query: string) {
  await page.getByTestId('find-input').fill(query)
}

/** Signed in with the long conversation open, its end shown. */
async function openLong(page: Page, name: string) {
  writeScript(script(freshLog(name)))
  await signedInWithAgent(page)
  await addExisting(page, 'Long one')
  await expect(contentOf(page).getByText('answer 199', { exact: true })).toBeVisible()
}

test('scrolling up draws more without moving the place', async ({ page }) => {
  await openLong(page, 'long-scroll')
  // At the bottom, with only the last part drawn.
  await expect(page.getByTestId('jump-latest')).toHaveCount(0)
  expect(await turnsOf(page).count()).toBeLessThan(TURNS)

  // One part drawn above: the block that was first stays where it was.
  const before = await turnsOf(page).count()
  const mark = await scrollerOf(page).evaluate((el) => {
    el.scrollTop = 10
    const first = el.querySelector<HTMLElement>('[data-test=turn]')!
    return { key: first.dataset.turnKey!, top: first.getBoundingClientRect().top }
  })
  await expect.poll(() => turnsOf(page).count()).toBeGreaterThan(before)
  const after = await contentOf(page)
    .locator(`[data-turn-key="${mark.key}"]`)
    .evaluate((el) => el.getBoundingClientRect().top)
  expect(Math.abs(after - mark.top)).toBeLessThanOrEqual(2)

  // All the way up: the first item shows.
  await expect
    .poll(
      async () => {
        await scrollerOf(page).evaluate((el) => {
          el.scrollTop = 0
        })
        return turnsOf(page).count()
      },
      // Each scroll to the top draws one more part, of as many turns as this machine draws in a few
      // ms. By default the polls end up a second apart, and 15 of them may not reach the first turn.
      { timeout: 15_000, intervals: [100] },
    )
    .toBe(TURNS)
  await expect(contentOf(page).getByText('question 0 needle platypus', { exact: true })).toBeVisible()
})

test('find reaches the top of a long conversation at once', async ({ page }) => {
  await openLong(page, 'long-find')
  expect(await turnsOf(page).count()).toBeLessThan(TURNS)
  await contentOf(page).getByText('question 199', { exact: true }).click()
  await page.keyboard.press('Control+F')
  await expect(barOf(page)).toBeVisible()

  // The count is of the whole conversation from the start, and the first match is gone to.
  await find(page, 'needle')
  await expect(countOf(page)).toHaveText('1/3')
  await expect(contentOf(page).getByText('question 0 needle platypus', { exact: true })).toBeInViewport()

  await page.keyboard.press('Enter')
  await page.keyboard.press('Enter')
  await expect(countOf(page)).toHaveText('3/3')
  await expect(contentOf(page).getByText('question 4 needle', { exact: true })).toBeInViewport()
  await page.keyboard.press('Enter')
  await expect(countOf(page)).toHaveText('1/3')

  await find(page, 'platypus')
  await expect(countOf(page)).toHaveText('1/1')
})
