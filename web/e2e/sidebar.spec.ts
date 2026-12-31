import { mkdirSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { expect, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting as addEarlier,
  removeAgents,
  rowsOf,
  sidebarOf,
  signIn,
  signOut,
  test,
  work,
  writeScript,
} from './helpers'

const AGENT = 'e2e sidebar'
const sub = join(work, 'side-e2e')

const S_A = '55555555-5555-4555-8555-555555555551'
const S_B = '55555555-5555-4555-8555-555555555552'
const S_C = '55555555-5555-4555-8555-555555555553'

const at = 1765000000
const history = (title: string) => ({
  items: [{ type: 'user', text: `About ${title}.` }],
  title,
  updatedAt: at,
})
const existing = (...titles: [string, string][]) => ({
  existing: titles.map(([agentSessionId, title]) => ({ agentSessionId, title, updatedAt: at })),
  history: Object.fromEntries(titles.map(([id, title]) => [id, history(title)])),
})

const done = { type: 'turn_ended', data: { reason: 'done' } }

test.beforeEach(() => {
  mkdirSync(sub, { recursive: true })
})

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
  rmSync(sub, { recursive: true, force: true })
})

async function addExisting(page: Page, title: string, folder: string) {
  await addEarlier(page, title, folder)
  await expect(page.getByTestId('narrow-title')).toHaveText(title)
}

async function resume(page: Page) {
  await page.getByTestId('resume').click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
}

async function say(page: Page, words: string) {
  await page.getByTestId('chat-input').fill(words)
  await page.getByTestId('chat-input').press('Enter')
}

const titlesOf = (page: Page) => rowsOf(page).getByTestId('session-title')
const foldersOf = (page: Page) => sidebarOf(page).getByTestId('project-name')
const cardOf = (page: Page, title: string) => rowsOf(page).filter({ hasText: title })

test('folders, order, search and delete', async ({ page }) => {
  writeScript({
    ...existing([S_A, 'Alpha'], [S_B, 'Beta'], [S_C, 'Gamma']),
    live: {
      prompts: [
        {
          steps: [
            { type: 'text', data: { messageId: 'm1', delta: 'Sure.' } },
            { type: 'title', data: { title: 'Alpha renamed' } },
            done,
          ],
        },
      ],
    },
  })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)

  await addExisting(page, 'Alpha', work)
  await addExisting(page, 'Beta', sub)
  await expect(foldersOf(page)).toHaveText(['side-e2e', 'work'])
  const toggles = sidebarOf(page).getByTestId('project-toggle')
  await expect(toggles.nth(0)).toHaveAttribute('data-tip', sub)
  await expect(toggles.nth(1)).toHaveAttribute('data-tip', work)
  await expect(titlesOf(page)).toHaveText(['Beta', 'Alpha'])

  await cardOf(page, 'Alpha').click()
  await resume(page)
  await say(page, 'hello')
  await expect(page.locator('[data-item=assistant]')).toHaveText(['Sure.'])
  await expect(titlesOf(page)).toHaveText(['Beta', 'Alpha renamed'])
  await expect(foldersOf(page)).toHaveText(['side-e2e', 'work'])

  await addExisting(page, 'Gamma', work)
  await expect(foldersOf(page)).toHaveText(['work', 'side-e2e'])
  await expect(titlesOf(page)).toHaveText(['Gamma', 'Alpha renamed', 'Beta'])
  await page.reload()
  await expect(foldersOf(page)).toHaveText(['work', 'side-e2e'])
  await expect(titlesOf(page)).toHaveText(['Gamma', 'Alpha renamed', 'Beta'])

  const search = sidebarOf(page).getByRole('searchbox', { name: 'Search title, folder, agent' })
  await search.fill('SIDE-E2E')
  await expect(titlesOf(page)).toHaveText(['Beta'])
  await search.fill('renamed')
  await expect(titlesOf(page)).toHaveText(['Alpha renamed'])
  await search.fill(AGENT)
  await expect(titlesOf(page)).toHaveCount(3)
  await search.fill('nothing like it')
  await expect(rowsOf(page)).toHaveCount(0)
  await expect(sidebarOf(page).getByText('No matching conversations')).toBeVisible()
  await sidebarOf(page).getByRole('button', { name: 'Clear search' }).click()
  await expect(search).toHaveValue('')
  await expect(titlesOf(page)).toHaveCount(3)

  const subRow = sidebarOf(page).getByTestId('project').filter({ hasText: 'side-e2e' })
  await subRow.getByRole('button', { name: 'New conversation in side-e2e' }).click()
  const dialog = page.getByRole('dialog', { name: 'New', exact: true })
  await expect(dialog.getByLabel('Working folder')).toHaveValue(sub)
  await expect(dialog.getByLabel('Working folder')).toHaveAttribute('readonly', '')
  await expect(dialog.getByLabel('Working folder')).not.toBeEditable()
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toBeHidden()

  const url = page.url()
  await cardOf(page, 'Beta').hover()
  await cardOf(page, 'Beta').locator('..').getByRole('button', { name: 'Delete “Beta”' }).click()
  const confirm = page.getByRole('dialog', { name: 'Delete “Beta”' })
  await expect(confirm.getByTestId('remove-session-text')).toHaveText(
    `Remove "Beta" from Alweice Hub? The conversation stays in ${AGENT}'s own history; you can bring it back later with /resume.`,
  )
  expect(page.url()).toBe(url)
  await confirm.getByRole('button', { name: 'Cancel' }).click()
  await expect(confirm).toBeHidden()
  await expect(titlesOf(page)).toHaveCount(3)
  await cardOf(page, 'Beta').hover()
  await cardOf(page, 'Beta').locator('..').getByRole('button', { name: 'Delete “Beta”' }).click()
  await confirm.getByRole('button', { name: 'Remove' }).click()
  await expect(confirm).toBeHidden()
  await expect(titlesOf(page)).toHaveText(['Gamma', 'Alpha renamed'])
  await expect(foldersOf(page)).toHaveText(['work'])
  expect(page.url()).toBe(url)
})

test('signing out stays signed out on back', async ({ page }) => {
  writeScript(existing([S_A, 'Alpha']))
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addExisting(page, 'Alpha', work)
  await expect(page.getByTestId('item')).toHaveCount(1)

  await signOut(page)
  await expect(page).toHaveURL(/\/login$/)
  await page.goBack()
  await expect(page).toHaveURL(/\/login$/)
  await expect(page.getByLabel('Password')).toBeVisible()
  await expect(page.getByTestId('item')).toHaveCount(0)
  await expect(page.getByTestId('sidebar')).toHaveCount(0)
})
