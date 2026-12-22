import { readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import { coreUrl, expect, signIn, test, work } from './helpers'

// A file edited in its tab in a real browser against a real core (PRD-40): the editor's own style
// sheets get past the CSP, what is typed gets to the disk, and what could not be saved outlives
// loading the page again (IndexedDB).
const FILE = join(work, 'file-edit-e2e.js')

test.afterEach(() => {
  rmSync(FILE, { force: true })
})

async function openFile(page: Page) {
  await signIn(page)
  const res = await page.request.post('/api/files/link', {
    data: { machine: 'local', path: FILE },
    headers: { Origin: coreUrl, 'Content-Type': 'application/json' },
  })
  expect(res.ok(), `${res.status()} ${await res.text()}`).toBe(true)
  const { code } = (await res.json()) as { code: string }
  await page.goto(`/files/${code}`)
  return page.getByTestId('text-editor').locator('.cm-content')
}
const onDisk = () => readFileSync(FILE, 'utf8')

test('the editor has its style, and what is typed is saved to the disk', async ({ page }) => {
  const refused: string[] = []
  page.on('console', (m) => {
    if (/Content.Security.Policy/i.test(m.text())) refused.push(m.text())
  })
  writeFileSync(FILE, 'const a = 1\nplain\n')
  const content = await openFile(page)
  await expect(content.locator('.cm-line').first()).toHaveText('const a = 1')

  const number = page.getByTestId('text-editor').locator('.cm-lineNumbers')
  const left = (await number.boundingBox())!
  const text = (await content.boundingBox())!
  expect(left.width).toBeGreaterThan(0)
  expect(left.x + left.width).toBeLessThanOrEqual(text.x + 1)
  expect(Math.abs(left.y - text.y)).toBeLessThan(20)
  await expect(content).toHaveCSS('font-family', /mono/i)
  const colorOf = (selector: string) =>
    content.locator(selector).first().evaluate((el) => getComputedStyle(el).color)
  // The language comes a little after the text.
  await expect(content.locator('.cm-line').first().locator('span').first()).toHaveText('const')
  expect(await colorOf('.cm-line span')).not.toBe(await colorOf('.cm-line:nth-child(2)'))

  await content.click()
  await page.keyboard.press('ControlOrMeta+End')
  await page.keyboard.type('// typed')
  await expect.poll(onDisk).toBe('const a = 1\nplain\n// typed')
  await expect(page.getByTestId('edit-status')).toHaveText('Saved')
  expect(refused).toEqual([])
})

test('what could not be saved is there after loading the page again, then saved', async ({ page }) => {
  writeFileSync(FILE, 'one\n')
  const saves = '**/api/files/edit'
  await page.route(saves, (route) =>
    route.request().method() === 'PUT' ? route.abort() : route.fallback(),
  )
  const content = await openFile(page)
  await content.click()
  await page.keyboard.press('ControlOrMeta+End')
  await page.keyboard.type('two')
  await expect(page.getByTestId('edit-status')).toHaveText('Not saved')

  await page.reload()
  await expect(content).toContainText('two')
  await expect(page.getByTestId('edit-status')).toHaveText('Not saved')
  expect(onDisk()).toBe('one\n')

  await page.unroute(saves)
  await expect.poll(onDisk, { timeout: 15_000 }).toBe('one\ntwo')
  await expect(page.getByTestId('edit-status')).toHaveText('Saved')
})
