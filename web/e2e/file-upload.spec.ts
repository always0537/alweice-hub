import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import { expect, signIn, test, work } from './helpers'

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

async function panelAtFolder(page: Page) {
  await signIn(page)
  await page.getByTestId('files-button').click()
  await page.getByTestId('panel-path').fill(folder)
  await page.getByTestId('panel-path').press('Enter')
}

async function upload(page: Page, file: { name: string; buffer: Buffer }) {
  const chooser = page.waitForEvent('filechooser')
  await page.locator('[data-test=panel-action][data-action=upload]').click()
  await (await chooser).setFiles({ ...file, mimeType: 'application/octet-stream' })
}

test('a file uploaded from the page shows in the tree, the same on disk', async ({ page }) => {
  writeFileSync(join(folder, 'there.txt'), 'x')
  await panelAtFolder(page)
  await expect(treeOf(page).getByText('there.txt')).toBeVisible()

  const buffer = Buffer.from(Array.from({ length: 100 * 1024 }, (_, i) => (i * 7) % 256))
  await upload(page, { name: 'blob.bin', buffer })

  await expect(treeOf(page).getByText('blob.bin', { exact: true })).toBeVisible()
  await expect(page.getByTestId('file-notice-text')).toHaveText('Uploaded blob.bin.')
  expect(readFileSync(join(folder, 'blob.bin')).equals(buffer)).toBe(true)
})
