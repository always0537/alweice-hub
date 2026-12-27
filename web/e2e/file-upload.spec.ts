import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import { expect, signIn, test, work } from './helpers'

// Uploading (PRD-38 C7) in a real browser against a real core: a file chosen on the page arrives
// on the disk byte for byte, and the progress bar coming and going leaves the tree where it was
// scrolled to. The core sends uploads no faster than 4 MiB a second here (`cargo xtask e2e`), so
// the bar shows long enough to be seen. Each test has a folder of its own under the work folder.

let folder = ''

test.beforeEach(async ({ page }, info) => {
  folder = join(work, `upload-${info.testId}`)
  rmSync(folder, { recursive: true, force: true })
  mkdirSync(folder, { recursive: true })
  await page.setViewportSize({ width: 1280, height: 800 })
})

test.afterEach(() => {
  rmSync(folder, { recursive: true, force: true })
})

const treeOf = (page: Page) => page.getByTestId('tree')
const scrollTopOf = (page: Page) => treeOf(page).evaluate((el) => el.scrollTop)

async function panelAtFolder(page: Page) {
  await signIn(page)
  await page.getByTestId('files-button').click()
  await page.getByTestId('panel-path').fill(folder)
  await page.getByTestId('panel-path').press('Enter')
}

/** Chooses `file` with the top Upload button. */
async function upload(page: Page, file: { name: string; buffer: Buffer }) {
  const chooser = page.waitForEvent('filechooser')
  await page.locator('[data-test=panel-action][data-action=upload]').click()
  await (await chooser).setFiles({ ...file, mimeType: 'application/octet-stream' })
}

test('a file uploaded from the page shows in the tree, the same on disk', async ({ page }) => {
  writeFileSync(join(folder, 'there.txt'), 'x')
  await panelAtFolder(page)
  await expect(treeOf(page).getByText('there.txt')).toBeVisible()

  // NUL and bytes that are not UTF-8 among them: nothing may be read as text on the way.
  const buffer = Buffer.from(Array.from({ length: 100 * 1024 }, (_, i) => (i * 7) % 256))
  await upload(page, { name: 'blob.bin', buffer })

  await expect(treeOf(page).getByText('blob.bin', { exact: true })).toBeVisible()
  await expect(page.getByTestId('file-notice-text')).toHaveText('Uploaded blob.bin.')
  expect(readFileSync(join(folder, 'blob.bin')).equals(buffer)).toBe(true)
})

test('the progress bar coming and going leaves the tree where it was', async ({ page }) => {
  // '-' sorts before the '.' that the name of the file still being sent starts with.
  for (let i = 1; i <= 150; i++) {
    writeFileSync(join(folder, `-f${String(i).padStart(3, '0')}.txt`), 'x')
  }
  await panelAtFolder(page)
  await expect(treeOf(page).getByText('f001.txt')).toBeVisible()
  await treeOf(page).evaluate((el) => (el.scrollTop = 1400))
  const top = await scrollTopOf(page)
  expect(top).toBeGreaterThan(1000)

  // Named to sort after every row, also while it is being sent: its row coming and going does not
  // move those above it.
  await upload(page, { name: 'zz-big.bin', buffer: Buffer.alloc(20 * 1024 * 1024, 1) })
  await expect(page.getByTestId('upload-progress')).toBeVisible()
  expect(Math.abs((await scrollTopOf(page)) - top)).toBeLessThanOrEqual(1)

  await expect(page.getByTestId('upload-progress')).toBeHidden({ timeout: 30_000 })
  await expect(page.getByTestId('file-notice-text')).toHaveText('Uploaded zz-big.bin.')
  expect(Math.abs((await scrollTopOf(page)) - top)).toBeLessThanOrEqual(1)
})
