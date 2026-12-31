import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import {
  addAgent,
  expect,
  expectOk,
  home,
  openSettings,
  removeAgents,
  sidebarOf,
  signIn,
  test,
  withOwnSignIn,
} from './helpers'

const WORK = 'work'
const LONG = 'the agent with a name of forty letters .'
const [WORK_SETTINGS, LONG_SETTINGS] = ['.claude', '.claude-e2e'].map((folder) =>
  join(home, folder, 'settings.json'),
) as [string, string]
const FILES = [WORK_SETTINGS, LONG_SETTINGS]

const json = { 'Content-Type': 'application/json' }
let before: (string | null)[] = []
test.beforeEach(() => {
  before = FILES.map((file) => (existsSync(file) ? readFileSync(file, 'utf8') : null))
})
test.afterEach(async () => {
  try {
    await withOwnSignIn(async (api) => {
      const res = await api.get('/api/variables')
      await expectOk(res, 'GET /api/variables')
      const { variables } = (await res.json()) as { variables: { name: string }[] }
      for (const { name } of variables) {
        const data = { name, agent: null }
        const removed = await api.post('/api/variables/remove', { data, headers: json })
        await expectOk(removed, `removing ${name}`)
        expect(((await removed.json()) as { failed: unknown[] }).failed).toEqual([])
      }
    })
  } finally {
    await removeAgents((name) => name === WORK || name === LONG)
    FILES.forEach((file, i) => {
      const text = before[i]
      if (typeof text === 'string') writeFileSync(file, text)
      else rmSync(file, { force: true })
    })
  }
})

function inSettings(file: string, name: string): string | undefined {
  if (!existsSync(file)) return undefined
  const { env } = JSON.parse(readFileSync(file, 'utf8')) as { env?: Record<string, string> }
  return env?.[name]
}

async function start(page: Page) {
  await signIn(page)
  await addAgent(page, '', WORK)
  await addAgent(page, join(home, '.claude-e2e'), LONG)
  const dialog = await openSettings(page, 'variables')
  await expect(dialog.getByTestId('no-variables')).toBeVisible()
  return dialog
}
const button = (place: Locator | Page, name: string) => place.getByRole('button', { name, exact: true })
const row = (dialog: Locator, name: string) =>
  dialog.getByTestId('variable').filter({ has: button(dialog.page(), name) })
const agentRow = (dialog: Locator, name: string, agent: string) =>
  row(dialog, name).getByTestId('variable-agent').filter({ hasText: agent })

test('what is set is in the settings of the agents until it is deleted (V26)', async ({ page }) => {
  let dialog = await start(page)
  await dialog.getByTestId('variable-add').click()
  await page.keyboard.type('E2E_TOKEN')
  await dialog.getByTestId('variable-form-value').fill('for all')
  await dialog.getByTestId('variable-form-save').click()
  await expect(row(dialog, 'E2E_TOKEN').getByTestId('variable-shared')).toHaveText('Shared ••••••')
  await expect(dialog.getByTestId('variable-add')).toBeFocused()

  await dialog.getByTestId('variable-paste').click()
  await dialog.getByTestId('variable-paste-text').fill('E2E_URL=https://e2e.test/?a=b\noops')
  await expect(dialog.getByTestId('variable-paste-problem')).toHaveText('Line 2: there is no "="')
  await dialog.getByTestId('variable-paste-save').click()
  await expect(dialog.getByTestId('variable-paste-text')).toHaveValue('oops')
  await dialog.getByTestId('variable-paste-cancel').click()
  for (const file of FILES) {
    await expect.poll(() => inSettings(file, 'E2E_TOKEN')).toBe('for all')
    await expect.poll(() => inSettings(file, 'E2E_URL')).toBe('https://e2e.test/?a=b')
  }

  await button(dialog, 'Show E2E_URL').click()
  await expect(dialog.getByTestId('variable-value')).toHaveText('https://e2e.test/?a=b')
  await button(dialog, 'Hide E2E_URL').click()
  await expect(dialog.getByTestId('variable-value')).toHaveCount(0)

  await button(dialog, 'E2E_TOKEN').click()
  await button(dialog, `Set own value E2E_TOKEN for ${LONG}`).click()
  await page.keyboard.type('its own')
  await dialog.getByTestId('variable-form-save').click()
  const has = () => agentRow(dialog, 'E2E_TOKEN', LONG).getByTestId('variable-agent-has')
  await expect(has()).toHaveText('Own ••••••')
  await expect.poll(() => inSettings(LONG_SETTINGS, 'E2E_TOKEN')).toBe('its own')
  expect(inSettings(WORK_SETTINGS, 'E2E_TOKEN')).toBe('for all')

  await page.reload()
  await expect(sidebarOf(page)).toBeVisible()
  dialog = await openSettings(page, 'variables')
  await expect(dialog.getByTestId('variable-name')).toHaveText(['E2E_TOKEN', 'E2E_URL'])
  await button(dialog, 'E2E_TOKEN').click()
  await expect(has()).toHaveText('Own ••••••')
  await button(dialog, `Show E2E_TOKEN for ${LONG}`).click()
  await expect(dialog.getByTestId('variable-value')).toHaveText('its own')

  await button(dialog, 'Delete E2E_TOKEN').click()
  await dialog.getByTestId('variable-delete-go').click()
  await expect(dialog.getByTestId('variable-name')).toHaveText(['E2E_URL'])
  for (const file of FILES) {
    await expect.poll(() => inSettings(file, 'E2E_TOKEN')).toBeUndefined()
    expect(inSettings(file, 'E2E_URL')).toBe('https://e2e.test/?a=b')
  }
})
