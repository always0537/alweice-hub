import { expect, type Page } from '@playwright/test'
import {
  addAgent,
  freshLog,
  lastFolderFilledIn,
  openNewConversation,
  removeAgents,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

const AGENT = 'e2e commands'

const done = { type: 'turn_ended', data: { reason: 'done' } }
const delay = (delayMs: number) => ({ delayMs })
const compactEnded = (ok: boolean) => ({ type: 'compact_ended', data: { ok } })
const failed = (message: string) => ({ type: 'turn_ended', data: { reason: 'error', message } })

const BUSY = 'A compaction is already queued or running'

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')
const inputOf = (page: Page) => page.getByTestId('chat-input')
const compactOf = (page: Page) => page.getByTestId('compact')
const dividerOf = (page: Page) => contentOf(page).getByTestId('compaction-divider')
const workingOf = (page: Page) => page.getByTestId('working')
const bubbleOf = (page: Page, words: string) =>
  contentOf(page)
    .locator('[data-item=user]')
    .filter({ has: page.getByTestId('item-text').getByText(words, { exact: true }) })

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
  await expect(inputOf(page)).toBeVisible()
}

test('the compact button compacts and comes back', async ({ page }) => {
  writeScript({
    log: freshLog('command-entry-button'),
    live: { commands: [{ steps: [delay(2000), compactEnded(true), done] }] },
  })
  await signedInWithAgent(page)
  await newSession(page)
  await expect(page.getByTestId('context-meter')).toHaveCount(0)
  await expect(compactOf(page)).toBeVisible()
  await expect(compactOf(page)).toBeEnabled()
  await expect(compactOf(page)).toHaveAttribute('data-tip', 'Compact conversation')

  await compactOf(page).click()
  await expect(bubbleOf(page, '/compact')).toBeVisible()
  await expect(workingOf(page)).toHaveText('Compacting conversation…')
  await expect(compactOf(page)).toBeDisabled()
  await expect(compactOf(page)).toHaveAttribute('data-tip', BUSY)
  await expect(compactOf(page)).toHaveAttribute('aria-label', 'Compact conversation')

  await expect(dividerOf(page)).toHaveText('Conversation compacted · manual')
  await expect(workingOf(page)).toHaveCount(0)
  await expect(compactOf(page)).toBeEnabled()
  await expect(compactOf(page)).toHaveAttribute('data-tip', 'Compact conversation')

  writeScript({
    live: {
      commands: [
        { steps: [delay(1000), compactEnded(false), failed('Error: No messages to compact')] },
      ],
    },
  })
  await compactOf(page).click()
  await expect(compactOf(page)).toBeDisabled()
  await expect(contentOf(page).getByTestId('notice')).toHaveText(
    'This turn failed: Error: No messages to compact',
  )
  await expect(compactOf(page)).toBeEnabled()
  await expect(dividerOf(page)).toHaveCount(1)
})
