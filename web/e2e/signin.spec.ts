import { createServer, type Server } from 'node:http'
import type { AddressInfo } from 'node:net'
import { expect, test, type Page } from '@playwright/test'

const password = process.env.HUB_E2E_PASSWORD ?? ''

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
  // PRD-07: signing in lands on the conversations, no longer the agent page.
  await expect(page).toHaveURL(/\/$/)

  await page.reload()
  await expect(sidebarOf(page)).toBeVisible()

  // Close the browser context and open a new one with the same stored cookies.
  const storage = await context.storageState()
  await context.close()
  const reopened = await browser.newContext({ storageState: storage })
  const again = await reopened.newPage()
  // The old agent page's address opens Agent settings over the conversations.
  await again.goto('/agents')
  await expect(again.getByRole('dialog', { name: 'Agent settings' })).toBeVisible()
  await expect(again).toHaveURL(/\/$/)
  await again.getByRole('dialog').getByRole('button', { name: 'Done' }).click()
  await expect(again.getByRole('dialog')).toHaveCount(0)

  await sidebarOf(again).getByRole('button', { name: 'Sign out' }).click()
  await expect(again).toHaveURL(/\/login$/)
  await expect(again.getByLabel('Password')).toBeVisible()
  expect(await signedIn(again)).toBe(false)
  await reopened.close()
})

test('a wrong password says so', async ({ page }) => {
  await page.goto('/login')
  await page.getByLabel('Password').fill('not the password')
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(page.getByText('Wrong password.')).toBeVisible()
  await expect(page).toHaveURL(/\/login$/)
})

test('a page on another site cannot sign the user out', async ({ page, context }) => {
  await signIn(page)
  const core = new URL(page.url()).origin

  // Another site on this machine: same host, other port, so the browser even sends the cookie.
  const site: Server = createServer((_req, res) => {
    res.writeHead(200, { 'Content-Type': 'text/html' })
    res.end('<!doctype html><title>other site</title>')
  })
  await new Promise<void>((resolve) => site.listen(0, '127.0.0.1', resolve))
  const port = (site.address() as AddressInfo).port
  try {
    const other = await context.newPage()
    await other.goto(`http://127.0.0.1:${port}/`)
    const outcomes = await other.evaluate(async (core) => {
      const attempt = async (headers: Record<string, string>, mode: RequestMode = 'cors') => {
        try {
          const r = await fetch(`${core}/api/auth/logout`, {
            method: 'POST',
            credentials: 'include',
            mode,
            headers,
          })
          return `status ${r.status}`
        } catch {
          return 'blocked'
        }
      }
      return [
        await attempt({}),
        await attempt({ 'Content-Type': 'application/json' }),
        // Sent for sure, with the cookie; the page just cannot read the answer.
        await attempt({}, 'no-cors'),
      ]
    }, core)
    // Without Content-Type: sent, refused by the Origin check (403), answer hidden by CORS.
    // With JSON: the preflight (OPTIONS) gets 405, so the POST is never sent.
    expect(outcomes).toEqual(['blocked', 'blocked', 'status 0'])
    await other.close()
  } finally {
    await new Promise((resolve) => site.close(resolve))
  }

  expect(await signedIn(page)).toBe(true)
  await page.reload()
  await expect(sidebarOf(page)).toBeVisible()
})
