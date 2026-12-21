import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import { coreUrl, expect, signIn, test, work } from './helpers'

// Cut, copy, paste and dragging in the files panel's tree (PRD-38 S6b) in a real browser against
// a real core: the tree's scroll position and the focus as the paste progress comes and goes,
// and that pastes and drops reach the disk. The core waits 40ms per item of a job
// (`HUB_TEST_JOB_ITEM_DELAY_MS`), so a job of 50 files shows its progress for about 2 seconds.
// Each test works in a folder of its own under `work`, and takes it away after.

const ROW = 28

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
const scrollTopOf = (page: Page) => treeOf(page).evaluate((el) => el.scrollTop)
const progressOf = (page: Page) => page.getByTestId('paste-progress')

/** Signed in, a tab open so the files button shows, and the panel at the test's folder. */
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

async function waitForRows(page: Page, n: number) {
  await expect
    .poll(() => treeOf(page).evaluate((el) => el.scrollHeight), { timeout: 15_000 })
    .toBe(n * ROW)
}

async function bottomOf(el: Locator): Promise<number> {
  const box = await el.boundingBox()
  if (!box) throw new Error('no box')
  return box.y + box.height
}

async function pick(page: Page, name: string, label: string) {
  await itemNamed(page, name).click({ button: 'right' })
  const menu = page.getByTestId('row-menu')
  await expect(menu).toBeVisible()
  await menu.getByRole('menuitem', { name: label, exact: true }).click()
}

test('the paste progress keeps the tree where it is (V11)', async ({ page }) => {
  // big: 50 files to copy; zone: where they go, with 200 files so the tree scrolls.
  files(join(folder, 'big'), 50, 'b')
  mkdirSync(join(folder, 'zone', 'dest'), { recursive: true })
  files(join(folder, 'zone'), 200)
  await openFolder(page, join('zone', 'f001.txt'))
  // zone first: once big is open, zone is below the rows drawn.
  await itemNamed(page, 'zone').click()
  await expect(itemNamed(page, 'dest')).toBeVisible()
  await itemNamed(page, 'big').click()
  // big and its 50 files; zone, and dest and the 200 files in it.
  await waitForRows(page, 2 + 50 + 1 + 200)

  await pick(page, 'big', 'Copy')
  await treeOf(page).evaluate((el) => (el.scrollTop = 1400))
  await expect(itemNamed(page, 'dest')).toBeVisible()
  expect(await scrollTopOf(page)).toBe(1400)

  await pick(page, 'dest', 'Paste')
  await expect(progressOf(page)).toBeVisible()
  await expect(progressOf(page)).toContainText(/Copying \d+ of 50/)
  expect(Math.abs((await scrollTopOf(page)) - 1400)).toBeLessThanOrEqual(1)

  await expect(progressOf(page)).toHaveCount(0, { timeout: 15_000 })
  await expect(page.getByTestId('file-notice')).toContainText('Copied 50 items.')
  expect(Math.abs((await scrollTopOf(page)) - 1400)).toBeLessThanOrEqual(1)
  expect(existsSync(join(folder, 'zone', 'dest', 'big', 'b050.txt'))).toBe(true)
  await page.getByTestId('file-notice-close').click()
  await expect(page.getByTestId('file-notice')).toHaveCount(0)

  // The row with the focus at the bottom of the view: the progress would cover it, so the tree
  // scrolls it into view. This job is started elsewhere; it shows all the same.
  const height = await treeOf(page).evaluate((el) => el.clientHeight)
  const last = treeOf(page).locator(
    `[data-test=tree-row][data-index="${Math.floor((1400 + height) / ROW) - 1}"]`,
  )
  await last.getByTestId('tree-item').click({ button: 'right' })
  await expect(page.getByTestId('row-menu')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(last.getByTestId('tree-item')).toBeFocused()
  await post(page, '/api/files/jobs', {
    op: 'copy',
    sources: [join(folder, 'big')],
    dest: folder,
  })
  await expect(progressOf(page)).toBeVisible()
  await expect
    .poll(async () => (await bottomOf(last)) - (await bottomOf(treeOf(page))))
    .toBeLessThanOrEqual(0)
  expect(await scrollTopOf(page)).toBeGreaterThan(1400)
  await expect(progressOf(page)).toHaveCount(0, { timeout: 15_000 })
})

test('pastes and drops reach the disk (V12)', async ({ page }) => {
  files(folder, 3)
  mkdirSync(join(folder, 'd1'))
  mkdirSync(join(folder, 'outer', 'solo'), { recursive: true })
  writeFileSync(join(folder, 'outer', 'solo', 'only.txt'), 'only\n')
  await openFolder(page, 'f001.txt')
  await expect(itemNamed(page, 'f003.txt')).toBeVisible()

  // Cut and pasted into another folder: moved.
  await pick(page, 'f001.txt', 'Cut')
  await expect(rowNamed(page, 'f001.txt')).toHaveAttribute('data-cut', 'true')
  await pick(page, 'd1', 'Paste')
  await expect(rowNamed(page, 'f001.txt')).toHaveCount(0)
  await expect(page.getByTestId('file-notice')).toContainText('Moved f001.txt.')
  expect(existsSync(join(folder, 'd1', 'f001.txt'))).toBe(true)
  expect(existsSync(join(folder, 'f001.txt'))).toBe(false)

  // A folder copied and pasted where it is: a copy beside it.
  await itemNamed(page, 'outer').click()
  await pick(page, 'solo', 'Copy')
  await pick(page, 'outer', 'Paste')
  await expect(itemNamed(page, 'solo (1)')).toBeVisible()
  expect(existsSync(join(folder, 'outer', 'solo (1)', 'only.txt'))).toBe(true)
  expect(existsSync(join(folder, 'outer', 'solo', 'only.txt'))).toBe(true)

  // A row dragged onto a folder: moved.
  await rowNamed(page, 'f002.txt').dragTo(rowNamed(page, 'd1'))
  await expect(rowNamed(page, 'f002.txt')).toHaveCount(0)
  expect(existsSync(join(folder, 'd1', 'f002.txt'))).toBe(true)
  expect(existsSync(join(folder, 'f002.txt'))).toBe(false)
})
