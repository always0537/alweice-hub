import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import { coreUrl, expect, signIn, test, work } from './helpers'

let folder = ''

test.beforeEach(async ({ page }, info) => {
  folder = join(work, `paste-${info.testId}`)
  rmSync(folder, { recursive: true, force: true })
  mkdirSync(folder, { recursive: true })
  await page.setViewportSize({ width: 1280, height: 800 })
})

test.afterEach(() => {
  rmSync(folder, { recursive: true, force: true })
})

function files(dir: string, n: number, prefix = 'f') {
  mkdirSync(dir, { recursive: true })
  for (let i = 1; i <= n; i++) {
    writeFileSync(join(dir, `${prefix}${String(i).padStart(3, '0')}.txt`), `file ${i}\n`)
  }
}

async function post(page: Page, path: string, data: unknown) {
  const res = await page.request.post(path, {
    data,
    headers: { Origin: coreUrl, 'Content-Type': 'application/json' },
  })
  expect(res.ok(), `${res.status()} ${await res.text()}`).toBe(true)
  return res.json()
}

const treeOf = (page: Page) => page.getByTestId('tree')
const rowNamed = (page: Page, name: string) =>
  treeOf(page).locator('[data-test=tree-row]', {
    has: page.locator('[data-test=tree-name]', {
      hasText: new RegExp(`^${name.replace(/[.()]/g, '\\$&')}$`),
    }),
  })
const itemNamed = (page: Page, name: string) => rowNamed(page, name).getByTestId('tree-item')

async function openFolder(page: Page, first: string) {
  await signIn(page)
  const { code } = (await post(page, '/api/files/link', {
    machine: 'local',
    path: join(folder, first),
  })) as { code: string }
  await page.goto(`/files/${code}`)
  await page.getByTestId('files-button').click()
  const path = page.getByTestId('panel-path')
  await path.fill(folder)
  await path.press('Enter')
}

async function pick(page: Page, name: string, label: string) {
  await itemNamed(page, name).click({ button: 'right' })
  const menu = page.getByTestId('row-menu')
  await expect(menu).toBeVisible()
  await menu.getByRole('menuitem', { name: label, exact: true }).click()
}

test('pastes and drops reach the disk (V12)', async ({ page }) => {
  files(folder, 3)
  mkdirSync(join(folder, 'd1'))
  mkdirSync(join(folder, 'outer', 'solo'), { recursive: true })
  writeFileSync(join(folder, 'outer', 'solo', 'only.txt'), 'only\n')
  await openFolder(page, 'f001.txt')
  await expect(itemNamed(page, 'f003.txt')).toBeVisible()

  await pick(page, 'f001.txt', 'Cut')
  await expect(rowNamed(page, 'f001.txt')).toHaveAttribute('data-cut', 'true')
  await pick(page, 'd1', 'Paste')
  await expect(rowNamed(page, 'f001.txt')).toHaveCount(0)
  await expect(page.getByTestId('file-notice')).toContainText('Moved f001.txt.')
  expect(existsSync(join(folder, 'd1', 'f001.txt'))).toBe(true)
  expect(existsSync(join(folder, 'f001.txt'))).toBe(false)

  await itemNamed(page, 'outer').click()
  await pick(page, 'solo', 'Copy')
  await pick(page, 'outer', 'Paste')
  await expect(itemNamed(page, 'solo (1)')).toBeVisible()
  expect(existsSync(join(folder, 'outer', 'solo (1)', 'only.txt'))).toBe(true)
  expect(existsSync(join(folder, 'outer', 'solo', 'only.txt'))).toBe(true)

  await rowNamed(page, 'f002.txt').dragTo(rowNamed(page, 'd1'))
  await expect(rowNamed(page, 'f002.txt')).toHaveCount(0)
  expect(existsSync(join(folder, 'd1', 'f002.txt'))).toBe(true)
  expect(existsSync(join(folder, 'f002.txt'))).toBe(false)
})
