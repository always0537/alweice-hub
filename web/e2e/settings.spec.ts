// Settings (PRD-62) in a real browser: its size, what scrolls, and the keyboard. What its parts show
// and ask for is in tests/settings.test.ts.
import { expect } from '@playwright/test'
import { openSettings, sidebarOf, signIn, tabTo, test } from './helpers'

const SECTIONS = [
  'thisDevice',
  'agents',
  'systemPrompt',
  'plugins',
  'services',
  'variables',
  'machines',
  'devices',
] as const

for (const { name, width, height } of [
  { name: 'desktop', width: 1280, height: 500 },
  { name: 'phone', width: 320, height: 640 },
]) {
  test(`${name}: every part fits, in a window that keeps its size`, async ({ page }) => {
    await signIn(page)
    await page.setViewportSize({ width, height })
    if (name === 'phone') await page.getByRole('button', { name: 'Open conversation list' }).click()
    const dialog = await openSettings(page, 'thisDevice')
    const size = await dialog.boundingBox()
    const nav = dialog.getByRole('navigation', { name: 'Settings' })
    const content = dialog.getByTestId('settings-content')
    for (const section of SECTIONS) {
      const button = nav.getByTestId(`settings-nav-${section}`)
      await button.click()
      await expect(button).toHaveAttribute('aria-current', 'page')
      // Read: nothing in the part is on its way.
      await expect(content.getByText('Loading')).toHaveCount(0)
      expect(await dialog.boundingBox()).toEqual(size)
      for (const box of [dialog, nav, content, page.locator('html')]) {
        const [all, shown] = await box.evaluate((el) => [el.scrollWidth, el.clientWidth])
        expect(all, `${section}: ${box}`).toBeLessThanOrEqual(shown!)
      }
    }

    // The part scrolls by itself, and the next one starts at its top.
    await nav.getByTestId('settings-nav-agents').click()
    await expect(content.getByTestId('empty')).toBeVisible()
    const before = await nav.boundingBox()
    await content.hover()
    await page.mouse.wheel(0, 200)
    const scrolled = () => content.evaluate((el) => el.scrollTop)
    await expect.poll(scrolled).toBeGreaterThan(0)
    expect(await nav.boundingBox()).toEqual(before)
    await nav.getByTestId('settings-nav-plugins').click()
    expect(await scrolled()).toBe(0)
  })
}

test('the keyboard reaches every part, and closing gives the focus back', async ({ page }) => {
  await signIn(page)
  const dialog = await openSettings(page, 'thisDevice')
  await dialog.getByRole('button', { name: 'Close' }).focus()
  for (const section of SECTIONS) {
    const button = dialog.getByTestId(`settings-nav-${section}`)
    await tabTo(page, button)
    await page.keyboard.press('Enter')
    await expect(button).toHaveAttribute('aria-current', 'page')
    await expect(button).toBeFocused()
  }
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
  await expect(sidebarOf(page).getByTestId('settings')).toBeFocused()
})
