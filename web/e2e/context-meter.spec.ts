import { expect, type Page } from '@playwright/test'
import {
  addAgent,
  endShown,
  freshLog,
  lastFolderFilledIn,
  openNewConversation,
  removeAgents,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

const AGENT = 'e2e meter'

const done = { type: 'turn_ended', data: { reason: 'done' } }
const delay = (delayMs: number) => ({ delayMs })
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const usage = (used: number, size: number) => ({ type: 'usage', data: { used, size } })
const modelChanged = (model: string) => ({ type: 'model_changed', data: { model } })

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')
const meterOf = (page: Page) => page.getByTestId('context-meter')
const percentOf = (page: Page) => page.getByTestId('context-percent')

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

async function newSession(page: Page) {
  const dialog = await openNewConversation(page)
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  await expect(page.getByTestId('chat-input')).toBeVisible()
}

async function sendMessage(page: Page, message: string) {
  await page.getByTestId('chat-input').fill(message)
  await page.getByTestId('chat-input').press('Enter')
}

test('the context meter follows the agent', async ({ page }) => {
  writeScript({
    log: freshLog('context-meter'),
    live: {
      start: { events: [usage(46210, 200000)] },
      prompts: [
        {
          steps: [
            text('m1', 'Looking around.'),
            usage(160000, 200000),
            delay(3000),
            usage(190000, 200000),
            modelChanged('big'),
            done,
          ],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  await newSession(page)

  await expect(meterOf(page)).toBeVisible()
  await expect(percentOf(page)).toHaveText('Ctx 23%')
  await expect(meterOf(page)).toHaveCSS('border-top-width', '1px')
  const accent = await page.evaluate(() => {
    const probe = document.createElement('span')
    probe.className = 'text-accent'
    document.body.appendChild(probe)
    const color = getComputedStyle(probe).color
    probe.remove()
    return color
  })
  await expect(meterOf(page).locator('svg')).toHaveCSS('color', accent)
  await expect(meterOf(page)).toHaveAttribute('data-tip', '46k / 200k tokens')
  await expect(meterOf(page)).toHaveClass(/text-muted/)
  await meterOf(page).hover()
  await expect(page.getByRole('tooltip')).toHaveText('46k / 200k tokens')

  await page.reload()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await expect(percentOf(page)).toHaveText('Ctx 23%')

  await sendMessage(page, 'Look around')
  await expect(percentOf(page)).toHaveText('Ctx 80%')
  await expect(meterOf(page)).toHaveClass(/text-caution/)
  await expect(percentOf(page)).toHaveText('Ctx 95%')
  await expect(meterOf(page)).toHaveClass(/text-error/)
  await expect(page.getByTestId('working')).toHaveCount(0)
  await expect(meterOf(page)).toHaveAttribute('data-tip', '190k / 200k tokens')
  await expect(percentOf(page)).toHaveText('Ctx 95%')

  const answer = contentOf(page).getByText('Looking around.', { exact: true })
  await expect(answer).toBeVisible()
  await answer.click()
  await page.keyboard.press('Control+F')
  const input = page.getByTestId('find-input')
  await expect(input).toBeFocused()
  const count = page.getByTestId('find-count')
  await input.fill('around')
  await expect(count).toHaveText(/^[12]\/2$/)
  await input.fill('tokens')
  await expect(count).toHaveText('No results')
  await input.fill('95%')
  await expect(count).toHaveText('No results')
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('find-bar')).toBeHidden()

  await endShown(page)
  await expect(meterOf(page)).toHaveCount(0)
})

test('no meter before the agent reports', async ({ page }) => {
  writeScript({
    log: freshLog('context-meter-none'),
    live: { prompts: [{ steps: [text('m1', 'Looking around.'), done] }] },
  })
  await signedInWithAgent(page)
  await newSession(page)
  await expect(meterOf(page)).toHaveCount(0)

  await sendMessage(page, 'Look around')
  await expect(contentOf(page).getByText('Looking around.', { exact: true })).toBeVisible()
  await expect(page.getByTestId('working')).toHaveCount(0)
  await expect(meterOf(page)).toHaveCount(0)
  await expect(page.getByTestId('send')).toBeVisible()
  await expect(meterOf(page)).toHaveCount(0)

  await endShown(page)
})
