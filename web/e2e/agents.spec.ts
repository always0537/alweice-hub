import { expect } from '@playwright/test'
import { closeSettings, openAgentSettings, sidebarOf, signIn, test } from './helpers'

// `cargo xtask e2e` gives the core a temporary home folder with an empty `.claude` and a PATH
// holding only a fake `claude` that reports version 9.9.9.

test('scan, add, rename and remove an agent', async ({ page }) => {
  await signIn(page)
  let dialog = await openAgentSettings(page)

  const scan = dialog.getByTestId('scan')
  await expect(scan.getByRole('heading', { name: 'Detected CLIs' })).toBeVisible()
  await expect(scan.getByTestId('cli')).toHaveCount(1)
  await expect(scan.getByTestId('cli')).toContainText('Claude Code')
  await expect(scan.getByTestId('cli')).toContainText('9.9.9')
  await expect(
    dialog.getByText(
      'No agents registered on this machine. Add one above to pick it for new conversations.',
    ),
  ).toBeVisible()

  // Add, with the default folder picked from the suggestions.
  const form = dialog.getByTestId('add-form')
  await expect(form.getByRole('heading', { name: 'Add an agent' })).toBeVisible()
  await expect(form.locator('#add-type')).toContainText('Claude Code')
  await form.getByRole('button', { name: '~/.claude (default)' }).click()
  await form.getByLabel('Name').fill('e2e agent')
  await form.getByRole('button', { name: 'Add', exact: true }).click()
  const row = dialog.getByTestId('agent')
  await expect(row).toHaveCount(1)
  await expect(row.getByTestId('name')).toHaveText('e2e agent')
  await expect(row.getByTestId('folder')).toContainText('(default)')
  await expect(row.getByTestId('status')).toHaveText('Not signed in')
  await expect(row.getByTestId('hint')).toHaveCount(0)
  await expect(form.getByLabel('Name')).toHaveValue('')

  // The same folder again is refused, next to the Config folder field (not the name: the
  // folder is what is already registered).
  await form.getByLabel('Config folder').fill('~/.claude')
  await form.getByLabel('Name').fill('e2e other')
  await form.getByRole('button', { name: 'Add', exact: true }).click()
  await expect(form.getByTestId('folder-error')).toContainText(
    'is already registered as "e2e agent".',
  )
  await expect(form.getByTestId('name-error')).toHaveCount(0)
  await expect(row).toHaveCount(1)

  // Sign in: the fake `claude` ends well at once, which is a sign-in that got through.
  await row.getByRole('button', { name: 'Sign in', exact: true }).click()
  await expect(row.getByTestId('sign-in-text')).toHaveText('Signed in.')

  // Rename in the row; Escape there leaves renaming, not the dialog.
  await row.getByRole('button', { name: 'Rename' }).click()
  await row.getByTestId('rename-input').fill('e2e renamed')
  await row.getByTestId('rename-input').press('Escape')
  await expect(row.getByTestId('rename-input')).toHaveCount(0)
  await expect(dialog).toBeVisible()
  await expect(row.getByTestId('name')).toHaveText('e2e agent')
  await row.getByRole('button', { name: 'Rename' }).click()
  await row.getByTestId('rename-input').fill('e2e renamed')
  await row.getByRole('button', { name: 'Save' }).click()
  await expect(row.getByTestId('name')).toHaveText('e2e renamed')

  // Still there after a reload.
  await page.reload()
  await expect(sidebarOf(page)).toBeVisible()
  dialog = await openAgentSettings(page)
  await expect(dialog.getByTestId('agent').getByTestId('name')).toHaveText('e2e renamed')

  // Remove, after confirming in the row.
  await dialog.getByTestId('agent').getByRole('button', { name: 'Remove' }).click()
  await expect(dialog.getByTestId('remove-text')).toContainText(
    'Remove "e2e renamed"? Removes only this entry from the Hub; the folder',
  )
  await dialog.getByTestId('confirm-remove').click()
  const none = dialog.getByText(
    'No agents registered on this machine. Add one above to pick it for new conversations.',
  )
  await expect(none).toBeVisible()
  await expect(dialog.getByRole('button', { name: 'Add', exact: true })).toBeFocused()
  await closeSettings(page)
  await page.reload()
  dialog = await openAgentSettings(page)
  await expect(none).toBeVisible()

  // Escape closes it.
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
})

test('the old agents address opens Agent settings', async ({ page }) => {
  await signIn(page)
  await page.goto('/agents')
  await expect(page.getByRole('dialog', { name: 'Settings', exact: true })).toBeVisible()
  await expect(page.getByTestId('settings-heading')).toHaveText('Agents')
  await expect(page).toHaveURL(/\/$/)
  await expect(page.getByRole('dialog')).toHaveCount(1)
})
