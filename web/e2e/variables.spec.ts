// Variables of Settings (PRD-68) in a real browser with a real core: that what is saved is there after a
// reload and in the agents' settings, small screens, and what stays put while the list is read again.
// Everything else is in tests/variables-page.test.ts.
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
// A value shared by all is written to both.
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
    // Before the agents: what is left of them would stay in their settings.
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

/** What a variable is in an agent's settings. */
function inSettings(file: string, name: string): string | undefined {
  if (!existsSync(file)) return undefined
  const { env } = JSON.parse(readFileSync(file, 'utf8')) as { env?: Record<string, string> }
  return env?.[name]
}

/** Signed in with both agents, and the page shown. */
async function start(page: Page) {
  await signIn(page)
  await addAgent(page, '', WORK)
  await addAgent(page, join(home, '.claude-e2e'), LONG)
  const dialog = await openSettings(page, 'variables')
  await expect(dialog.getByTestId('no-variables')).toBeVisible()
  return dialog
}
/** As another window would. */
async function save(page: Page, ...set: { name: string; agent: string | null; value: string }[]) {
  const res = await page.request.put('/api/variables', { data: { set }, headers: json })
  await expectOk(res, 'PUT /api/variables')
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

test('320 px wide: all of it fits, and every button can be pressed (V27)', async ({ page }) => {
  const dialog = await start(page)
  const NAME = `E2E_${'N'.repeat(96)}`
  const value = 'v'.repeat(100)
  await save(page, { name: NAME, agent: null, value })
  await expect(row(dialog, NAME)).toBeVisible()
  await page.setViewportSize({ width: 320, height: 640 })

  const manager = dialog.getByTestId('variable-manager')
  async function fits(state: string) {
    for (const box of [dialog, dialog.getByTestId('settings-content'), page.locator('html')]) {
      const [all, shown] = await box.evaluate((el) => [el.scrollWidth, el.clientWidth])
      expect(all, `${state}: ${box}`).toBeLessThanOrEqual(shown!)
    }
    for (const one of await manager.getByRole('button').all()) await one.click({ trial: true })
  }

  await button(dialog, NAME).click()
  await button(dialog, `Show ${NAME}`).click()
  await expect(dialog.getByTestId('variable-value')).toHaveText(value)
  await fits('opened')

  await button(dialog, `Set own value ${NAME} for ${LONG}`).click()
  await page.keyboard.type(value)
  await fits('own value')
  await dialog.getByTestId('variable-form-save').click()
  await button(dialog, `Show ${NAME} for ${LONG}`).click()
  await expect(dialog.getByTestId('variable-value')).toHaveText(value)
  await fits('own value shown')

  await dialog.getByTestId('variable-add').click()
  await page.keyboard.type(NAME)
  await dialog.getByTestId('variable-form-value').fill(value)
  await dialog.getByTestId('variable-form-agent').getByRole('button').click()
  await dialog.getByRole('option', { name: LONG }).click()
  await expect(dialog.getByTestId('variable-form-replaces')).toBeVisible()
  await fits('add')

  await dialog.getByTestId('variable-paste').click()
  await dialog.getByTestId('variable-paste-text').fill(`${NAME}=${value}\n${value}`)
  await expect(dialog.getByTestId('variable-paste-replaces')).toBeVisible()
  await fits('paste')
  await dialog.getByTestId('variable-paste-cancel').click()

  await button(dialog, `Delete ${NAME}`).click()
  await expect(dialog.getByTestId('variable-delete-text')).toContainText(LONG)
  await fits('delete')
})

test('read again, the list stays open and where it was scrolled to (V28)', async ({ page }) => {
  const dialog = await start(page)
  const names = Array.from({ length: 30 }, (_, i) => `E2E_${10 + i}`)
  await save(page, ...names.map((name) => ({ name, agent: null, value: 'x' })))
  await button(dialog, 'E2E_25').click()
  const line = agentRow(dialog, 'E2E_25', LONG)
  await expect(line).toBeVisible()
  const content = dialog.getByTestId('settings-content')
  await content.hover()
  await page.mouse.wheel(0, 120)
  const places = async () => [
    await content.evaluate((el) => el.scrollTop),
    (await line.boundingBox())!.y,
  ]
  // Until the wheel has done its work.
  let last: number[] = []
  await expect
    .poll(async () => {
      const [now, old] = [await places(), last]
      last = now
      return now[0]! > 0 && now[0] === old[0]
    })
    .toBe(true)

  await save(page, { name: 'E2E_99', agent: null, value: 'x' })
  await expect(row(dialog, 'E2E_99')).toHaveCount(1)
  await expect(line).toBeVisible()
  expect(await places()).toEqual(last)
})
