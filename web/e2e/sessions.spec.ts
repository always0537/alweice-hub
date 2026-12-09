import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, test, type Page } from '@playwright/test'
import {
  addAgent,
  removeAgentsVia,
  rowsOf,
  scriptPath,
  sidebarOf,
  signIn,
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

async function openAddExisting(page: Page) {
  await sidebarOf(page).getByTestId('add-existing').click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByRole('heading', { name: 'Add existing session' })).toBeVisible()
  return dialog
}

/** Lists the existing sessions of the selected agent (the first ready one) in `folder`. */
async function listIn(page: Page, folder: string) {
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Working folder').fill(folder)
  await dialog.getByTestId('list-existing').click()
  await expect(dialog.getByTestId('list-existing')).toHaveText('List sessions')
}

/** Adds the existing session titled `title` from the work folder. */
async function addExisting(page: Page, title: string) {
  const dialog = await openAddExisting(page)
  await listIn(page, work)
  await dialog.getByTestId('existing-session').filter({ hasText: title }).click()
  await expect(dialog).toBeHidden()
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
  await removeAgentsVia(page.request, (name) => name === AGENT || name === OFF)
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
  await expect(page).toHaveURL(/\/agents$/)

  // 2. One signed-in agent and one that is not.
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addAgent(page, '', OFF)
  await expect(
    page.getByTestId('agent').filter({ hasText: AGENT }).getByTestId('status'),
  ).toHaveText('Ready')
  await expect(sidebar.getByText('No conversations on this machine yet')).toBeVisible()
  await expect(sidebar.getByTestId('add-existing')).toBeVisible()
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
  const dialog = await openAddExisting(page)
  await dialog.locator('#add-existing-agent').click()
  await expect(dialog.getByRole('option', { name: AGENT, exact: true })).not.toHaveAttribute(
    'aria-disabled',
    'true',
  )
  await expect(dialog.getByRole('option', { name: `${OFF} (Not signed in)` })).toHaveAttribute(
    'aria-disabled',
    'true',
  )
  await page.keyboard.press('Escape')
  await expect(dialog.locator('#add-existing-agent')).toContainText(AGENT)
  await page.route('**/existing-sessions*', async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 500))
    await route.continue()
  })
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('list-existing').click()
  await expect(dialog.getByTestId('list-existing')).toHaveText('Listing…')
  await expect(dialog.getByTestId('list-existing')).toBeDisabled()
  await expect(dialog.getByTestId('existing-title')).toHaveText(['Alpha', 'Untitled'])
  await page.unroute('**/existing-sessions*')

  // 4. Adding Alpha opens it.
  await dialog.getByTestId('existing-session').filter({ hasText: 'Alpha' }).click()
  await expect(dialog).toBeHidden()
  await expect(rowsOf(page)).toHaveCount(1)
  await expect(rowsOf(page).getByTestId('session-title')).toHaveText('Alpha')
  await expect(rowsOf(page).getByTestId('session-agent')).toHaveText(AGENT)
  // Its working folder is the group it is in.
  await expect(sidebar.getByTestId('folder-toggle')).toHaveAttribute('data-tip', work)
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  const alphaUrl = page.url()
  await expect(rowsOf(page)).toHaveAttribute('aria-current', 'page')
  await openAddExisting(page)
  await listIn(page, work)
  const alphaRow = dialog.getByTestId('existing-session').filter({ hasText: 'Alpha' })
  await expect(alphaRow.getByTestId('existing-added')).toHaveText('Added')
  await expect(alphaRow).toBeDisabled()
  await dialog.getByRole('button', { name: 'Close' }).click()
  await expect(dialog).toBeHidden()

  // 5. The conversation, as text; the id, copied.
  const content = page.getByTestId('content')
  const items = content.getByTestId('item')
  await expect(items).toHaveCount(5)
  await expect(items.nth(0)).toHaveText('Please refactor main.')
  await expect(items.nth(1)).toHaveText('Done; see <b>x</b> for the details.')
  await expect(content.locator('[data-test=items] b')).toHaveCount(0)
  await expect(content.getByTestId('tool-title')).toHaveText([
    'Read main.rs',
    'Run cargo test',
    'Search the docs',
  ])
  await expect(items.nth(2).getByTestId('tool-status')).toHaveText('Done')
  await expect(items.nth(3).getByTestId('tool-status')).toHaveText('Failed')
  await expect(items.nth(4).getByTestId('tool-status')).toHaveCount(0)
  // 8. The id shown is the agent's own.
  await expect(content.getByTestId('session-id')).toHaveText(S_A)
  await expect(page.locator('body')).not.toContainText('.claude-e2e')
  await content.getByTestId('copy-id').click()
  await expect(content.getByTestId('copy-id')).toHaveText('Copied')
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(S_A)
  await expect(content.getByTestId('copy-id')).toHaveText('Copy')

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
    await other.getByTestId('copy-id').click()
    await expect(other.getByTestId('copy-id')).toHaveText("Couldn't copy")
    await expect(other.getByTestId('copy-id')).toHaveText('Copy')
  } finally {
    await refusing.close()
  }

  // 6. PRD-07 (decision 8): the one added later goes on top, whatever its time; the sidebar
  // picks what is shown, and a reload keeps the one in the address.
  await addExisting(page, 'Untitled')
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
  await alpha().click()
  await expect(content.getByText("This session's history is no longer available.")).toBeVisible()
  writeScript(both)
  await page.reload()
  await alpha().click()
  await expect(content.getByTestId('item')).toHaveCount(5)

  // Unavailable sessions can still be removed, and added back.
  writeScript({
    existing,
    history: { [S_A]: { error: { kind: 'history_missing' } }, [S_B]: betaHistory },
  })
  await page.reload()
  await expect(content.getByText("This session's history is no longer available.")).toBeVisible()
  await content.getByTestId('remove-session').click()
  await page.getByTestId('confirm-remove-session').click()
  await expect(alpha()).toHaveCount(0)
  await expect(page.getByTestId('empty-title')).toHaveText('Pick a conversation')
  writeScript(both)
  await addExisting(page, 'Alpha')
  // Added again: it is the newest on the list now.
  await expect(rowsOf(page).getByTestId('session-title')).toHaveText(['Alpha', 'Beta'])
  await expect(content.getByTestId('item')).toHaveCount(5)

  // 10. Listing errors, as the core words them.
  const dialog = await openAddExisting(page)
  const problem = dialog.getByTestId('existing-error')
  await listIn(page, 'relative')
  await expect(problem).toHaveText("relative isn't an absolute path.")
  const missing = join(work, 'missing')
  await listIn(page, missing)
  await expect(problem).toHaveText(`${missing} doesn't exist or isn't a folder.`)
  writeScript({ ...both, listError: { kind: 'protocol', message: 'boom' } })
  await listIn(page, work)
  await expect(problem).toHaveText(
    `Couldn't list sessions for ${AGENT}: Unexpected reply from the CLI: boom`,
  )
  writeScript({ history: both.history })
  await listIn(page, work)
  await expect(dialog.getByTestId('no-existing')).toHaveText(
    `No sessions found for ${AGENT} in ${work}.`,
  )
  await dialog.getByRole('button', { name: 'Close' }).click()
  writeScript(both)

  // 11. Removing Beta, after confirming; its history is not touched.
  const before = readFileSync(scriptPath, 'utf8')
  await rowsOf(page).filter({ hasText: 'Beta' }).click()
  await content.getByTestId('remove-session').click()
  await expect(page.getByTestId('remove-session-text')).toHaveText(
    `Remove "Beta" from Alweice Hub? The conversation stays in ${AGENT}'s own history; you can add it back later.`,
  )
  await page.getByTestId('confirm-remove-session').click()
  await expect(rowsOf(page).filter({ hasText: 'Beta' })).toHaveCount(0)
  await expect(page.getByTestId('empty-title')).toHaveText('Pick a conversation')
  expect(readFileSync(scriptPath, 'utf8')).toBe(before)

  // 12. Removing the agent takes Alpha with it; the other agent has nothing to take.
  await alpha().click()
  await expect(rowsOf(page)).toHaveCount(1)
  await sidebarOf(page).getByTestId('agent-settings').click()
  await expect(page.getByRole('heading', { name: 'Agents' })).toBeVisible()
  await removeAgent(page, AGENT)
  await expect(page.getByTestId('remove-text')).toContainText(
    'Its 1 session(s) will also be removed from the list.',
  )
  await page.getByTestId('confirm-remove').click()
  await expect(rowsOf(page)).toHaveCount(0)
  await removeAgent(page, OFF)
  await expect(page.getByTestId('remove-text')).not.toContainText('session(s)')
  await page.getByTestId('confirm-remove').click()
  await expect(page.getByText('No agents yet. Add one to start.')).toBeVisible()

  // 13. A core that cannot be reached.
  await page.route('**/api/**', (route) => route.abort())
  await page.reload()
  await expect(
    page.getByText("Can't reach Alweice Hub. Is it running? Start it with alweice-hub start."),
  ).toBeVisible()
  await page.unroute('**/api/**')
  await page.getByRole('button', { name: 'Retry' }).click()
  await expect(page.getByRole('heading', { name: 'Agents' })).toBeVisible()
})
