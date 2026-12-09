import { expect, test, type Page } from '@playwright/test'

// `cargo xtask e2e` gives the core a temporary home folder with an empty `.claude` and a PATH
// holding only a fake `claude` that reports version 9.9.9.
const password = process.env.HUB_E2E_PASSWORD ?? ''

async function signIn(page: Page) {
  await page.goto('/login')
  await page.getByLabel('Password').fill(password)
  await page.getByRole('button', { name: 'Sign in' }).click()
  // Signing in lands on the conversations; the agent page is behind Agent settings.
  await expect(page.getByRole('complementary', { name: 'Conversations' })).toBeVisible()
  await page.getByTestId('agent-settings').click()
  await expect(page.getByRole('heading', { name: 'Agents' })).toBeVisible()
}

test('scan, add, rename and remove an agent', async ({ page }) => {
  await signIn(page)

  const scan = page.getByTestId('scan')
  await expect(scan.getByRole('heading', { name: 'Detected CLIs' })).toBeVisible()
  await expect(scan.getByTestId('cli')).toHaveCount(1)
  await expect(scan.getByTestId('cli')).toContainText('Claude Code')
  await expect(scan.getByTestId('cli')).toContainText('9.9.9')
  await expect(page.getByText('No agents yet. Add one to start.')).toBeVisible()

  // Add, with the default folder picked from the suggestions.
  await page.getByTestId('add-agent').click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.locator('#add-type')).toContainText('Claude Code')
  await dialog.getByRole('button', { name: '~/.claude (default)' }).click()
  await dialog.getByLabel('Name').fill('e2e agent')
  await dialog.getByRole('button', { name: 'Add', exact: true }).click()
  await expect(dialog).toBeHidden()
  const row = page.getByTestId('agent')
  await expect(row).toHaveCount(1)
  await expect(row.getByTestId('name')).toHaveText('e2e agent')
  await expect(row.getByTestId('folder')).toContainText('(default)')
  await expect(row.getByTestId('status')).toHaveText('Not signed in')
  await expect(row.getByTestId('hint')).toHaveText('Run claude in a terminal to sign in')

  // The same name again is refused, next to the Name field.
  await page.getByTestId('add-agent').click()
  await dialog.getByLabel('Folder').fill('~/.claude')
  await dialog.getByLabel('Name').fill('E2E AGENT')
  await dialog.getByRole('button', { name: 'Add', exact: true }).click()
  await expect(dialog.getByRole('alert')).toContainText('is already registered as "e2e agent".')
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()

  // Rename in the row.
  await row.getByRole('button', { name: 'Rename' }).click()
  await row.getByTestId('rename-input').fill('e2e renamed')
  await row.getByRole('button', { name: 'Save' }).click()
  await expect(row.getByTestId('name')).toHaveText('e2e renamed')
  await page.reload()
  await expect(page.getByTestId('agent').getByTestId('name')).toHaveText('e2e renamed')

  // Remove, after confirming.
  await page.getByTestId('agent').getByRole('button', { name: 'Remove' }).click()
  await expect(page.getByTestId('remove-text')).toContainText(
    'Remove "e2e renamed"? This only removes it from Alweice Hub; files in',
  )
  await page.getByTestId('confirm-remove').click()
  await expect(page.getByText('No agents yet. Add one to start.')).toBeVisible()
  await page.reload()
  await expect(page.getByText('No agents yet. Add one to start.')).toBeVisible()
})
