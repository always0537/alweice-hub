import { existsSync, mkdirSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { basename, join } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import { coreUrl, expect, signIn, test, work } from './helpers'

// Managing files from the files panel's tree (PRD-38 S6a) in a real browser against a real core:
// what only a browser shows, the tree's scroll position and where the focus goes as the
// selection bar and the result notice come and go and rows are added, renamed and deleted; and
// that the changes reach the disk. Each test works in a folder of its own under `work`, with 200
// files and a few folders, and takes it away after.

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

/** The code a file's address holds for `path` on this machine, as the core gives it. */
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
const barOf = (page: Page) => page.getByTestId('selection-bar')

/** Signed in, a tab open so the files button shows, and the panel at the test's folder. */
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

/** Until the tree holds `n` rows (every reading of the folder, also a watch's, is in). */
async function waitForRows(page: Page, n: number) {
  await expect
    .poll(() => treeOf(page).evaluate((el) => el.scrollHeight), { timeout: 15_000 })
    .toBe(n * ROW)
}

/** Scrolls the tree to `top` and waits until the rows there are drawn. */
async function scrollTreeTo(page: Page, top: number) {
  await treeOf(page).evaluate((el, t) => (el.scrollTop = t), top)
  await expect(treeOf(page).locator(`[data-index="${Math.floor(top / ROW) + 2}"]`)).toBeVisible()
  expect(await scrollTopOf(page)).toBe(top)
}

const rowAt = (page: Page, i: number) =>
  treeOf(page).locator(`[data-test=tree-row][data-index="${i}"]`)

async function topOf(el: Locator): Promise<number> {
  const box = await el.boundingBox()
  if (!box) throw new Error('no box')
  return box.y
}

async function bottomOf(el: Locator): Promise<number> {
  const box = await el.boundingBox()
  if (!box) throw new Error('no box')
  return box.y + box.height
}

/** The parts of the selection bar (count, actions, ✕) that are cut off or covered. */
const barPartsHidden = (page: Page) =>
  barOf(page).evaluate((bar) =>
    [...bar.querySelectorAll('[data-test=selection-number], [data-action], button')]
      .filter((el) => {
        const r = el.getBoundingClientRect()
        const at = [r.left + 1, r.right - 1].map((x) =>
          document.elementFromPoint(x, r.top + r.height / 2),
        )
        return el.scrollWidth > el.clientWidth + 1 || !at.every((hit) => hit && el.contains(hit))
      })
      .map((el) => el.textContent?.trim() || el.getAttribute('aria-label')),
  )

/** How many lines the selection bar's parts take. */
const barLines = (page: Page) =>
  barOf(page).evaluate((bar) => {
    const boxes = [...bar.querySelectorAll('[data-action], button')].map((el) =>
      el.getBoundingClientRect(),
    )
    return new Set(boxes.map((box) => Math.round(box.top))).size
  })

async function pick(page: Page, name: string, label: string) {
  await itemNamed(page, name).click({ button: 'right' })
  const menu = page.getByTestId('row-menu')
  await expect(menu).toBeVisible()
  await menu.getByRole('menuitem', { name: label, exact: true }).click()
}

test('the selection bar keeps the tree where it is (V15)', async ({ page }) => {
  await openFolder(page)
  await scrollTreeTo(page, 1400)
  const height = await treeOf(page).evaluate((el) => el.clientHeight)

  // A row in the middle of the view, selected: the bar comes, nothing on screen moves.
  const middle = rowAt(page, Math.floor((1400 + height / 2) / ROW))
  const before = await topOf(middle)
  await middle.getByTestId('tree-item').click({ modifiers: ['Control'] })
  await expect(barOf(page)).toBeVisible()
  await expect(barOf(page)).toContainText('1 selected')
  expect(Math.abs((await scrollTopOf(page)) - 1400)).toBeLessThanOrEqual(1)
  expect(Math.abs((await topOf(middle)) - before)).toBeLessThanOrEqual(1)

  await page.getByRole('button', { name: 'Clear selection' }).click()
  await expect(barOf(page)).toHaveCount(0)
  expect(Math.abs((await scrollTopOf(page)) - 1400)).toBeLessThanOrEqual(1)

  // The last row in view, selected: the bar would cover it, so the tree scrolls it into view.
  const last = rowAt(page, Math.floor((1400 + height) / ROW) - 1)
  await last.getByTestId('tree-item').click({ modifiers: ['Control'] })
  await expect(barOf(page)).toBeVisible()
  await expect
    .poll(async () => (await bottomOf(last)) - (await bottomOf(treeOf(page))))
    .toBeLessThanOrEqual(0)
  const scrolled = await scrollTopOf(page)
  expect(scrolled).toBeGreaterThan(1400)

  await page.getByRole('button', { name: 'Clear selection' }).click()
  await expect(barOf(page)).toHaveCount(0)
  expect(Math.abs((await scrollTopOf(page)) - scrolled)).toBeLessThanOrEqual(1)

  // All of the bar can be read and pressed, in the panel as it opens and on a phone (PRD-47 V11).
  await last.getByTestId('tree-item').click({ modifiers: ['Control'] })
  await expect(barOf(page).locator('[data-action=delete-permanently]')).toBeVisible()
  await expect(barOf(page).locator('[data-action=copy-path]')).toBeVisible()
  expect(await barPartsHidden(page)).toEqual([])
  // Two selected, all seven icons in one line in the panel as it opens.
  await rowAt(page, Number(await last.getAttribute('data-index')) - 1)
    .getByTestId('tree-item')
    .click({ modifiers: ['Control'] })
  await expect(page.getByTestId('selection-count')).toHaveText('2 selected')
  await expect(barOf(page).locator('[data-action], button')).toHaveCount(7)
  expect((await page.getByTestId('right-panel').boundingBox())?.width).toBe(280)
  expect(await barLines(page)).toBe(1)
  expect(await barPartsHidden(page)).toEqual([])
  await page.setViewportSize({ width: 320, height: 640 })
  await page.getByTestId('narrow-files').click()
  await expect(barOf(page)).toBeVisible()
  await expect.poll(() => barPartsHidden(page)).toEqual([])
})

test('the wheel scrolls away from the row with the focus, also after Set as root', async ({ page }) => {
  await openFolder(page)
  await page.getByTestId('panel-up').click()
  const name = basename(folder)
  await expect(rowNamed(page, name)).toHaveAttribute('aria-expanded', 'true')
  await pick(page, name, 'Set as root')
  await expect(page.getByTestId('panel-path')).toHaveValue(folder)
  await waitForRows(page, FILES + 2)

  const box = (await treeOf(page).boundingBox())!
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  for (let i = 0; i < 6; i++) await page.mouse.wheel(0, 400)
  await expect.poll(() => scrollTopOf(page)).toBeGreaterThanOrEqual(2000)
  const top = await scrollTopOf(page)
  await page.waitForTimeout(500)
  expect(await scrollTopOf(page)).toBe(top)
})

test('the result notice keeps the tree where it is (V16)', async ({ page }) => {
  await openFolder(page)
  await scrollTreeTo(page, 1400)
  const height = await treeOf(page).evaluate((el) => el.clientHeight)
  const name = (await rowAt(page, Math.floor((1400 + height / 3) / ROW))
    .getByTestId('tree-name')
    .textContent())!
  await pick(page, name, 'Delete')
  const notice = page.getByTestId('file-notice')
  await expect(notice).toContainText(`Deleted ${name}.`)
  await waitForRows(page, FILES + 1)
  expect(Math.abs((await scrollTopOf(page)) - 1400)).toBeLessThanOrEqual(1)
  await expect(notice).toHaveCount(0, { timeout: 15_000 })
  expect(Math.abs((await scrollTopOf(page)) - 1400)).toBeLessThanOrEqual(1)
})

test('the focus as rows are added, renamed and deleted (V17)', async ({ page }) => {
  await openFolder(page)

  // A new folder: its row is the folder's first, in view, with the focus.
  await pick(page, 'd1', 'New folder here')
  const field = page.getByTestId('tree-name-field')
  await expect(field).toBeFocused()
  const input = page.getByTestId('tree-input')
  expect(Number(await input.getAttribute('data-index'))).toBe(
    Number(await rowNamed(page, 'd1').getAttribute('data-index')) + 1,
  )
  expect(await bottomOf(input)).toBeLessThanOrEqual(await bottomOf(treeOf(page)))
  await field.fill('n1')
  await field.press('Enter')
  await expect(itemNamed(page, 'n1')).toBeFocused()

  // Escape: back on the folder.
  await pick(page, 'd1', 'New folder here')
  await expect(field).toBeFocused()
  await field.press('Escape')
  await expect(input).toHaveCount(0)
  await expect(itemNamed(page, 'd1')).toBeFocused()

  // Renamed: on the row with its new name, of the same height.
  await pick(page, 'f010.txt', 'Rename')
  await expect(field).toBeFocused()
  expect((await field.boundingBox())!.height).toBeLessThanOrEqual(ROW)
  await field.fill('g010.txt')
  await field.press('Enter')
  await expect(itemNamed(page, 'g010.txt')).toBeFocused()
  expect((await rowNamed(page, 'g010.txt').boundingBox())!.height).toBe(ROW)

  // Deleted: the next row, else the one before, else the folder. (g010.txt sorts last: the tree
  // went down with the focus.)
  await scrollTreeTo(page, 0)
  await pick(page, 'f020.txt', 'Delete')
  await expect(rowNamed(page, 'f020.txt')).toHaveCount(0)
  await expect(itemNamed(page, 'f021.txt')).toBeFocused()

  await treeOf(page).evaluate((el) => (el.scrollTop = el.scrollHeight))
  // The last row is g010.txt, renamed above.
  await pick(page, 'g010.txt', 'Delete')
  await expect(rowNamed(page, 'g010.txt')).toHaveCount(0)
  await expect(itemNamed(page, 'f200.txt')).toBeFocused()

  await scrollTreeTo(page, 0)
  await itemNamed(page, 'solo').click()
  await expect(itemNamed(page, 'only.txt')).toBeVisible()
  await pick(page, 'only.txt', 'Delete')
  await expect(rowNamed(page, 'only.txt')).toHaveCount(0)
  await expect(itemNamed(page, 'solo')).toBeFocused()
})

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

  // renamed.txt sorts last: the tree went down with the focus.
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
