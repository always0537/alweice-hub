import { expect } from '@playwright/test'
import { password, sidebarOf, signIn, test } from './helpers'

test('lock now locks and unlocks every tab', async ({ browser }) => {
  const context = await browser.newContext()
  try {
    const page1 = await context.newPage()
    const page2 = await context.newPage()
    await signIn(page1)
    await page2.goto('/')
    await expect(sidebarOf(page2)).toBeVisible()

    await sidebarOf(page1).getByTestId('lock-now').click()
    for (const page of [page1, page2]) {
      await expect(page.getByText('Alweice Hub is locked')).toBeVisible()
      await expect(sidebarOf(page)).toHaveCount(0)
    }

    await page2.getByTestId('lock-password').fill(password)
    await page2.getByTestId('lock-unlock').click()
    for (const page of [page1, page2]) {
      await expect(sidebarOf(page)).toBeVisible()
      await expect(page.getByText('Alweice Hub is locked')).toHaveCount(0)
      await expect(page).toHaveURL(/\/$/)
    }
  } finally {
    await context.close()
  }
})
