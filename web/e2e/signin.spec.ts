import { expect, type Page } from '@playwright/test'
import { password, signOut, test } from './helpers'

async function signIn(page: Page) {
  await page.goto('/login')
  await page.getByLabel('Password').fill(password)
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(page.getByRole('complementary', { name: 'Conversations' })).toBeVisible()
}

const sidebarOf = (page: Page) => page.getByRole('complementary', { name: 'Conversations' })

async function signedIn(page: Page): Promise<boolean> {
  const state = await page.request.get('/api/auth/state')
  return (await state.json()).signedIn
}

test('sign in, stay signed in across reloads and browser restarts, sign out', async ({
  browser,
}) => {
  const context = await browser.newContext()
  const page = await context.newPage()
  await page.goto('/')
  await expect(page).toHaveURL(/\/login$/)
  await expect(page).toHaveTitle('Alweice Hub')
  await signIn(page)
  await expect(page).toHaveURL(/\/$/)

  await page.reload()
  await expect(sidebarOf(page)).toBeVisible()

  const storage = await context.storageState()
  await context.close()
  const reopened = await browser.newContext({ storageState: storage })
  const again = await reopened.newPage()
  await again.goto('/')
  await expect(sidebarOf(again)).toBeVisible()

  await signOut(again)
  await expect(again).toHaveURL(/\/login$/)
  await expect(again.getByLabel('Password')).toBeVisible()
  expect(await signedIn(again)).toBe(false)
  await reopened.close()
})
