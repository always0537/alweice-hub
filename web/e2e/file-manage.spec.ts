import { existsSync, mkdirSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import { coreUrl, expect, signIn, test, work } from './helpers'

const FILES = 200
const ROW = 28

let folder = ''

test.beforeEach(async ({ page }, info) => {
  folder = join(work, `manage-${info.testId}`)
  rmSync(folder, { recursive: true, force: true })
  mkdirSync(folder, { recursive: true })
  for (let i = 1; i <= FILES; i++) {
    writeFileSync(join(folder, `f${String(i).padStart(3, '0')}.txt`), `file ${i}\n`)
  }
  mkdirSync(join(folder, 'd1'))
  mkdirSync(join(folder, 'solo'))
  writeFileSync(join(folder, 'solo', 'only.txt'), 'only\n')
  await page.setViewportSize({ width: 1280, height: 800 })
})

test.afterEach(() => {
  rmSync(folder, { recursive: true, force: true })
})

async function codeOf(page: Page, path: string): Promise<string> {
  const res = await page.request.post('/api/files/link', {
    data: { machine: 'local', path },
    headers: { Origin: coreUrl, 'Content-Type': 'application/json' },
  })
  expect(res.ok(), `${res.status()} ${await res.text()}`).toBe(true)
  return ((await res.json()) as { code: string }).code
}

const treeOf = (page: Page) => page.getByTestId('tree')
const rowNamed = (page: Page, name: string) =>
  treeOf(page).locator('[data-test=tree-row]', {
    has: page.locator('[data-test=tree-name]', { hasText: new RegExp(`^${name.replace('.', '\\.')}$`) }),
  })
const itemNamed = (page: Page, name: string) => rowNamed(page, name).getByTestId('tree-item')
const scrollTopOf = (page: Page) => treeOf(page).evaluate((el) => el.scrollTop)

async function openFolder(page: Page) {
  await signIn(page)
  await page.goto(`/files/${await codeOf(page, join(folder, 'f001.txt'))}`)
  await page.getByTestId('files-button').click()
  const path = page.getByTestId('panel-path')
  await path.fill(folder)
  await path.press('Enter')
  await expect(itemNamed(page, 'd1')).toBeVisible()
  await waitForRows(page, FILES + 2)
}

async function waitForRows(page: Page, n: number) {
  await expect
    .poll(() => treeOf(page).evaluate((el) => el.scrollHeight), { timeout: 15_000 })
    .toBe(n * ROW)
}

async function scrollTreeTo(page: Page, top: number) {
  await treeOf(page).evaluate((el, t) => (el.scrollTop = t), top)
  await expect(treeOf(page).locator(`[data-index="${Math.floor(top / ROW) + 2}"]`)).toBeVisible()
  expect(await scrollTopOf(page)).toBe(top)
}

async function pick(page: Page, name: string, label: string) {
  await itemNamed(page, name).click({ button: 'right' })
  const menu = page.getByTestId('row-menu')
  await expect(menu).toBeVisible()
  await menu.getByRole('menuitem', { name: label, exact: true }).click()
}

test('the changes reach the disk, and Undo puts a deleted file back (V18)', async ({ page }) => {
  await openFolder(page)

  await page.getByRole('button', { name: 'New folder', exact: true }).click()
  const field = page.getByTestId('tree-name-field')
  await field.fill('made')
  await field.press('Enter')
  await expect(itemNamed(page, 'made')).toBeVisible()
  expect(statSync(join(folder, 'made')).isDirectory()).toBe(true)

  await pick(page, 'f002.txt', 'Rename')
  await field.fill('renamed.txt')
  await field.press('Enter')
  await expect(itemNamed(page, 'renamed.txt')).toBeVisible()
  expect(existsSync(join(folder, 'f002.txt'))).toBe(false)
  expect(existsSync(join(folder, 'renamed.txt'))).toBe(true)

  await scrollTreeTo(page, 0)

  await pick(page, 'f003.txt', 'Delete')
  await expect(page.getByTestId('file-notice')).toContainText('Deleted f003.txt.')
  await expect(rowNamed(page, 'f003.txt')).toHaveCount(0)
  expect(existsSync(join(folder, 'f003.txt'))).toBe(false)

  await page.getByTestId('file-notice-undo').click()
  await expect(page.getByTestId('file-notice')).toContainText('Restored f003.txt.')
  await expect(itemNamed(page, 'f003.txt')).toBeVisible()
  expect(existsSync(join(folder, 'f003.txt'))).toBe(true)
})
