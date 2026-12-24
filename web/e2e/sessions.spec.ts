import { readFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
import { expect, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  earlierOptions,
  listIn,
  openAgentSettings,
  openDetails,
  openNewConversation,
  pickEarlier,
  removeAgents,
  rowsOf,
  scriptPath,
  sidebarOf,
  signIn,
  test,
  unfold,
  work,
  writeScript as writeAnyScript,
} from './helpers'

// Reading existing sessions through the session script (see helpers.ts). The tests share one core
// with the other specs, so each leaves no agent behind.

const S_A = '11111111-1111-4111-8111-111111111111'
const S_B = '22222222-2222-4222-8222-222222222222'
const AGENT = 'e2e sessions'
const OFF = 'e2e off'

const alphaHistory = {
  items: [
    { type: 'user', text: 'Please refactor main.' },
    { type: 'assistant', text: 'Done; see <b>x</b> for the details.', messageId: 'm1' },
    { type: 'tool', title: 'Read main.rs', ok: true, toolCallId: 't1' },
    { type: 'tool', title: 'Run cargo test', ok: false, toolCallId: 't2' },
    { type: 'tool', title: 'Search the docs', ok: null, toolCallId: 't3' },
  ],
  title: 'Alpha',
  updatedAt: 1765000000,
}

type Script = {
  existing?: { agentSessionId: string; title: string; updatedAt: number | null }[]
  listError?: { kind: string; message: string } | null
  history?: Record<string, unknown>
}

function writeScript(script: Script) {
  writeAnyScript(script)
}

async function removeAgent(page: Page, name: string) {
  await page
    .getByTestId('agent')
    .filter({ hasText: name })
    .getByRole('button', { name: 'Remove' })
    .click()
}

test.afterEach(async ({ page }) => {
  // Whatever happened, leave the shared core without this spec's agents and the script empty.
  writeScript({})
  await page.unrouteAll()
  await removeAgents((name) => name === AGENT || name === OFF)
})

test('add, open, copy and reorder sessions', async ({ page, context, browser }) => {
  writeScript({})
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])

  // 1. No agent yet: the sidebar says so, and the empty state sends to Agent settings.
  await signIn(page)
  const sidebar = sidebarOf(page)
  await expect(sidebar.getByText('No agents registered yet.')).toBeVisible()
  await expect(page.getByTestId('empty-title')).toHaveText('No agents registered yet')
  await page.getByTestId('empty-action').filter({ hasText: 'Agent settings' }).click()
  await expect(page.getByRole('dialog', { name: 'Agent settings' })).toBeVisible()
  await expect(page).toHaveURL(/\/$/)
  await page.getByRole('dialog').getByRole('button', { name: 'Done' }).click()

  // 2. One signed-in agent and one that is not.
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addAgent(page, '', OFF)
  const settings = await openAgentSettings(page)
  await expect(
    settings.getByTestId('agent').filter({ hasText: AGENT }).getByTestId('status'),
  ).toHaveText('Ready')
  await settings.getByRole('button', { name: 'Done' }).click()
  await expect(sidebar.getByText('No conversations on this machine yet')).toBeVisible()
  await page.goto('/')
  await expect(page.getByTestId('empty-title')).toHaveText('No conversations yet')
  await expect(page.getByTestId('empty-action')).toHaveText('New conversation')

  // 3. Two existing sessions; listing them.
  writeScript({
    existing: [
      { agentSessionId: S_A, title: 'Alpha', updatedAt: 1765000000 },
      { agentSessionId: S_B, title: '', updatedAt: 1764000000 },
    ],
    history: { [S_A]: alphaHistory },
  })
  const dialog = await openNewConversation(page)
  await dialog.locator('#new-conversation-agent').click()
  await expect(dialog.getByRole('option', { name: AGENT, exact: true })).not.toHaveAttribute(
    'aria-disabled',
    'true',
  )
  await expect(dialog.getByRole('option', { name: `${OFF} (Not signed in)` })).toHaveAttribute(
    'aria-disabled',
    'true',
  )
  await page.keyboard.press('Escape')
  await expect(dialog.locator('#new-conversation-agent')).toContainText(AGENT)
  await page.route('**/existing-sessions*', async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 500))
    await route.continue()
  })
  // Leaving the folder field lists what the agent has there, saying so meanwhile.
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByLabel('Working folder').blur()
  await expect(dialog.getByTestId('existing-status')).toHaveText(
    'Looking for earlier conversations…',
  )
  await expect(dialog.getByTestId('existing-status')).toHaveCount(0)
  await page.unroute('**/existing-sessions*')
  await dialog.locator('#new-conversation-pick').click()
  await expect(page.locator('#new-conversation-pick-list [role=option]').first()).toHaveText(
    'New conversation',
  )
  // Newest first, as the core lists them; one without a title shows as New conversation.
  await expect(earlierOptions(page)).toHaveCount(2)
  await expect(earlierOptions(page).nth(0)).toContainText('Alpha')
  await expect(earlierOptions(page).nth(1)).toContainText('New conversation')
  await page.keyboard.press('Escape')

  // 4. Adding Alpha opens it.
  await pickEarlier(page, 'Alpha')
  await dialog.getByTestId('add-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(rowsOf(page)).toHaveCount(1)
  await expect(rowsOf(page).getByTestId('session-title')).toHaveText('Alpha')
  await expect(rowsOf(page).getByTestId('session-agent')).toHaveText(AGENT)
  // Its working folder is the group it is in.
  await expect(sidebar.getByTestId('project-toggle')).toHaveAttribute('data-tip', work)
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  const alphaUrl = page.url()
  await expect(rowsOf(page)).toHaveAttribute('aria-current', 'page')
  await openNewConversation(page)
  await listIn(page, work)
  await dialog.locator('#new-conversation-pick').click()
  const alphaRow = earlierOptions(page).filter({ hasText: 'Alpha' })
  await expect(alphaRow).toContainText('Added')
  await expect(alphaRow).toHaveAttribute('aria-disabled', 'true')
  await alphaRow.click({ force: true })
  await expect(dialog.locator('#new-conversation-pick')).toHaveText('New conversation')
  await page.keyboard.press('Escape')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toBeHidden()

  // 5. The conversation, as text; the id, copied.
  const content = page.getByTestId('content')
  const items = content.getByTestId('item')
  // The ended turn's tool calls are a shut group: opened to see every item.
  await expect(content.getByTestId('group-summary')).toBeVisible()
  await unfold(page)
  await expect(items).toHaveCount(5)
  await expect(items.nth(0)).toHaveText('Please refactor main.')
  await expect(items.nth(1)).toHaveText('Done; see <b>x</b> for the details.')
  await expect(content.locator('[data-test=items] b')).toHaveCount(0)
  await expect(content.getByTestId('tool-title')).toHaveText([
    'Read main.rs',
    'Run cargo test',
    'Search the docs',
  ])
  await expect(items.nth(2).getByTestId('tool')).toHaveAttribute('data-state', 'done')
  await expect(items.nth(3).getByTestId('tool')).toHaveAttribute('data-state', 'failed')
  await expect(items.nth(3).getByTestId('tool-status')).toHaveText('Failed')
  // Ended without a result: not running.
  await expect(items.nth(4).getByTestId('tool')).toHaveAttribute('data-state', 'done')
  await expect(content.getByTestId('tool-status')).toHaveCount(1)
  // 8. The id shown (in the details, PRD-07) is the agent's own.
  const details = await openDetails(page)
  await expect(details.getByTestId('session-id')).toHaveText(S_A)
  await expect(page.locator('body')).not.toContainText('.claude-e2e')
  await details.getByTestId('copy-id').click()
  await expect(details.getByTestId('copy-id')).toHaveText('Copied')
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(S_A)
  await expect(details.getByTestId('copy-id')).toHaveText('Copy')
  await page.keyboard.press('Escape')

  const refusing = await browser.newContext({ storageState: await context.storageState() })
  try {
    const other = await refusing.newPage()
    await other.addInitScript(() => {
      Object.defineProperty(navigator, 'clipboard', {
        value: { writeText: () => Promise.reject(new Error('denied')) },
        configurable: true,
      })
    })
    await other.goto(alphaUrl)
    await (await openDetails(other)).getByTestId('copy-id').click()
    await expect(other.getByTestId('copy-id')).toHaveText("Couldn't copy")
    await expect(other.getByTestId('copy-id')).toHaveText('Copy')
  } finally {
    await refusing.close()
  }

  // 6. PRD-07 (decision 8): the one added later goes on top, whatever its time; the sidebar
  // picks what is shown, and a reload keeps the one in the address.
  await addExisting(page, 'New conversation')
  await expect(rowsOf(page).getByTestId('session-title')).toHaveText(['New conversation', 'Alpha'])
  await rowsOf(page).nth(1).click()
  await expect(page).toHaveURL(alphaUrl)
  await expect(page.getByTestId('session-id')).toHaveText(S_A)
  await rowsOf(page).nth(0).click()
  await expect(page.getByTestId('session-id')).toHaveText(S_B)
  const untitledUrl = page.url()
  await page.goBack()
  await expect(page).toHaveURL(alphaUrl)
  await expect(page.getByTestId('session-id')).toHaveText(S_A)
  await page.goForward()
  await expect(page.getByTestId('session-id')).toHaveText(S_B)
  await page.reload()
  await expect(rowsOf(page)).toHaveCount(2)
  await expect(page).toHaveURL(untitledUrl)
  await expect(page.getByTestId('session-id')).toHaveText(S_B)
  await rowsOf(page).nth(1).click()

  // 7. Its history now has a title and a newer time: opening it updates it where it is.
  writeScript({
    existing: [
      { agentSessionId: S_A, title: 'Alpha', updatedAt: 1765000000 },
      { agentSessionId: S_B, title: '', updatedAt: 1764000000 },
    ],
    history: {
      [S_A]: alphaHistory,
      [S_B]: {
        items: [{ type: 'user', text: 'Second thoughts.' }],
        title: 'Beta',
        updatedAt: 1766000000,
      },
    },
  })
  await expect(rowsOf(page).getByTestId('session-title')).toHaveText(['New conversation', 'Alpha'])
  await rowsOf(page).nth(0).click()
  await expect(page.getByTestId('content').getByTestId('item')).toHaveText(['Second thoughts.'])
  await expect(rowsOf(page).getByTestId('session-title')).toHaveText(['Beta', 'Alpha'])
  // Alpha with a newer change does not move up either.
  writeScript({
    existing: [
      { agentSessionId: S_A, title: 'Alpha', updatedAt: 1765000000 },
      { agentSessionId: S_B, title: '', updatedAt: 1764000000 },
    ],
    history: {
      [S_A]: { ...alphaHistory, title: 'Alpha again', updatedAt: 1767000000 },
      [S_B]: {
        items: [{ type: 'user', text: 'Second thoughts.' }],
        title: 'Beta',
        updatedAt: 1766000000,
      },
    },
  })
  // An ended conversation seen before comes back from the cache without being read again
  // (PRD-14); a reload empties the cache, so opening it reads the new history.
  await page.reload()
  await rowsOf(page).nth(1).click()
  await expect(rowsOf(page).getByTestId('session-title')).toHaveText(['Beta', 'Alpha again'])
  await page.reload()
  await expect(rowsOf(page).getByTestId('session-title')).toHaveText(['Beta', 'Alpha again'])
  await expect(page.getByTestId('content').getByTestId('session-id')).toHaveText(S_A)
})

test('unavailable, remove and errors', async ({ page }) => {
  const existing = [
    { agentSessionId: S_A, title: 'Alpha', updatedAt: 1765000000 },
    { agentSessionId: S_B, title: 'Beta', updatedAt: 1766000000 },
  ]
  const betaHistory = {
    items: [{ type: 'user', text: 'Second thoughts.' }],
    title: 'Beta',
    updatedAt: 1766000000,
  }
  const both = { existing, history: { [S_A]: alphaHistory, [S_B]: betaHistory } }
  writeScript(both)
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addAgent(page, '', OFF)
  await addExisting(page, 'Alpha')
  await addExisting(page, 'Beta')
  await expect(rowsOf(page).getByTestId('session-title')).toHaveText(['Beta', 'Alpha'])
  const content = page.getByTestId('content')
  const alpha = () => rowsOf(page).filter({ hasText: 'Alpha' })

  // 9. A history that is gone, then back.
  writeScript({
    existing,
    history: { [S_A]: { error: { kind: 'history_missing' } }, [S_B]: betaHistory },
  })
  // Alpha was shown already: it would come back from the cache without being read again
  // (PRD-14); a reload empties the cache, so opening it reads the history again.
  await page.reload()
  await alpha().click()
  await expect(content.getByText("This conversation's history is no longer available.")).toBeVisible()
  writeScript(both)
  await page.reload()
  await alpha().click()
  await expect(content.getByTestId('group-summary')).toBeVisible()
  await unfold(page)
  await expect(content.getByTestId('item')).toHaveCount(5)

  // Unavailable sessions can still be removed, and added back.
  writeScript({
    existing,
    history: { [S_A]: { error: { kind: 'history_missing' } }, [S_B]: betaHistory },
  })
  await page.reload()
  await expect(content.getByText("This conversation's history is no longer available.")).toBeVisible()
  // PRD-07 (decision 14): removing is on the sidebar card's ×.
  await alpha().locator('..').getByTestId('delete-session').click()
  await page.getByTestId('confirm-remove-session').click()
  await expect(alpha()).toHaveCount(0)
  // Its tab closes, and the tab next to it (Beta) shows (PRD-37).
  await expect(page.getByTestId('narrow-title')).toHaveText('Beta')
  writeScript(both)
  await addExisting(page, 'Alpha')
  // Added again: it is the newest on the list now.
  await expect(rowsOf(page).getByTestId('session-title')).toHaveText(['Alpha', 'Beta'])
  await expect(content.getByTestId('group-summary')).toBeVisible()
  await unfold(page)
  await expect(content.getByTestId('item')).toHaveCount(5)

  // 10. Listing errors, as the core words them.
  const dialog = await openNewConversation(page)
  const problem = dialog.getByTestId('existing-status')
  await listIn(page, 'relative')
  await expect(problem).toHaveText("relative isn't an absolute path.")
  const missing = join(work, 'missing')
  await listIn(page, missing)
  await expect(problem).toHaveText(`${missing} doesn't exist or isn't a folder.`)
  writeScript({ ...both, listError: { kind: 'protocol', message: 'boom' } })
  await listIn(page, work)
  await expect(problem).toHaveText(
    `Couldn't list ${AGENT}'s conversations: Unexpected reply from the CLI: boom`,
  )
  // Enter in the folder field tries again.
  writeScript({ history: both.history })
  await listIn(page, work)
  await expect(problem).toHaveText(`No earlier conversations for ${AGENT} in ${work}.`)
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  writeScript(both)

  // 11. Removing Beta, after confirming; its history is not touched.
  const before = readFileSync(scriptPath, 'utf8')
  await rowsOf(page).filter({ hasText: 'Beta' }).click()
  await rowsOf(page).filter({ hasText: 'Beta' }).locator('..').getByTestId('delete-session').click()
  await expect(page.getByTestId('remove-session-text')).toHaveText(
    `Remove "Beta" from Alweice Hub? The conversation stays in ${AGENT}'s own history; you can bring it back later with /resume.`,
  )
  await page.getByTestId('confirm-remove-session').click()
  await expect(rowsOf(page).filter({ hasText: 'Beta' })).toHaveCount(0)
  // Its tab closes, and the tab next to it (Alpha) shows (PRD-37).
  await expect(page.getByTestId('narrow-title')).toHaveText('Alpha')
  expect(readFileSync(scriptPath, 'utf8')).toBe(before)

  // 12. Removing the agent takes Alpha with it; the other agent has nothing to take.
  await alpha().click()
  await expect(rowsOf(page)).toHaveCount(1)
  await openAgentSettings(page)
  await removeAgent(page, AGENT)
  await expect(page.getByTestId('remove-text')).toContainText(
    'Its 1 conversation(s) will also be removed from the list.',
  )
  await page.getByTestId('confirm-remove').click()
  await expect(rowsOf(page)).toHaveCount(0)
  await removeAgent(page, OFF)
  await expect(page.getByTestId('remove-text')).not.toContainText('conversation(s)')
  await page.getByTestId('confirm-remove').click()
  await expect(
    page.getByText(
      'No agents registered on this machine. Add one above to pick it for new conversations.',
    ),
  ).toBeVisible()

  // 13. A core that cannot be reached.
  await page.route('**/api/**', (route) => route.abort())
  await page.reload()
  await expect(
    page.getByText("Can't reach Alweice Hub. Is it running? Start it with alweice-hub start."),
  ).toBeVisible()
  await page.unroute('**/api/**')
  await page.getByRole('button', { name: 'Retry' }).click()
  await expect(page.getByTestId('empty-title')).toHaveText('No agents registered yet')
})

// The whole way, which only a real core shows: adding a conversation makes the core keep its
// folder, and New conversation then fills it in and offers it first.
test('the working folder offers the folders used last (PRD-36)', async ({ page }) => {
  writeScript({
    existing: [{ agentSessionId: S_A, title: 'Alpha', updatedAt: 1765000000 }],
    history: { [S_A]: alphaHistory },
  })
  await signIn(page)
  // A new agent: its list starts empty.
  await addAgent(page, '~/.claude-e2e', AGENT)
  let dialog = await openNewConversation(page)
  const field = () => dialog.getByLabel('Working folder')
  await expect(dialog.locator('#new-conversation-agent')).toContainText(AGENT)
  await expect(field()).toHaveValue('')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toBeHidden()

  await addExisting(page, 'Alpha')

  dialog = await openNewConversation(page)
  await expect(field()).toHaveValue(work)
  await field().click()
  const first = page.getByRole('listbox', { name: 'Recent folders' }).getByRole('option').first()
  await expect(first).toContainText(basename(work))
  await expect(first).toContainText(dirname(work))
})
