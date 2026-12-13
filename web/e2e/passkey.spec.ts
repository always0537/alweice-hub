// Fingerprint unlock (PRD-27) with a real browser and a real core: Chromium's virtual
// authenticator (DevTools Protocol, `WebAuthn` domain) stands in for the device's fingerprint
// reader. Passkeys work at `http://localhost`, not at `127.0.0.1` (the specs' `baseURL`), so this
// spec signs in at `localhost` and uses only full `localhost` addresses from the page: a sign-in's
// cookie belongs to the host it was made at. The page's own requests reach the core (which
// listens on 127.0.0.1) however `localhost` resolves; Node's requests are not used here.
import { expect } from '@playwright/test'
import { coreUrl, password, sidebarOf, test } from './helpers'

const url = coreUrl.replace('127.0.0.1', 'localhost')

test('register a passkey, lock, unlock with it', async ({ browser }) => {
  const context = await browser.newContext()
  try {
    const page = await context.newPage()
    // Before anything asks the browser for a passkey.
    const cdp = await context.newCDPSession(page)
    await cdp.send('WebAuthn.enable')
    await cdp.send('WebAuthn.addVirtualAuthenticator', {
      options: {
        protocol: 'ctap2',
        transport: 'internal',
        hasResidentKey: true,
        hasUserVerification: true,
        isUserVerified: true,
        automaticPresenceSimulation: true,
      },
    })

    await page.goto(url + '/login')
    await page.getByLabel('Password').fill(password)
    await page.getByRole('button', { name: 'Sign in' }).click()
    await expect(sidebarOf(page)).toBeVisible()

    // Asked once after signing in; within the minute no password is needed.
    const prompt = page.getByRole('dialog', { name: 'Unlock with fingerprint or face next time?' })
    await expect(prompt).toBeVisible()
    await prompt.getByRole('button', { name: 'Set up', exact: true }).click()
    await expect(prompt).toBeHidden()

    // The device list says so too.
    await sidebarOf(page).getByTestId('devices').click()
    const devices = page.getByRole('dialog', { name: 'Devices' })
    const mine = devices.getByTestId('device').filter({ hasText: 'This device' })
    await expect(mine.getByTestId('device-passkey')).toHaveText('Fingerprint on')
    await devices.getByRole('button', { name: 'Close' }).click()
    await expect(devices).toBeHidden()

    await sidebarOf(page).getByTestId('lock-now').click()
    await expect(page.getByTestId('lock-screen')).toBeVisible()
    const unlock = page.getByTestId('lock-passkey')
    await expect(unlock).toHaveText('Unlock')
    await unlock.click()
    await expect(sidebarOf(page)).toBeVisible()
    await expect(page.getByTestId('lock-screen')).toHaveCount(0)
    await expect(page).toHaveURL(url + '/')

    // No sign-in left behind for the next spec of this worker.
    await sidebarOf(page).getByTestId('sign-out').click()
    await expect(page).toHaveURL(url + '/login')
  } finally {
    await context.close()
  }
})
