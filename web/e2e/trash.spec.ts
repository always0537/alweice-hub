import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import { coreUrl, expect, signIn, test, work } from './helpers'

// Recently deleted (PRD-38 C8) in a real browser against a real core: what only layout shows
// (the tree kept as it was behind it, the list keeping its place as rows come above) and the trip
// to the core and the disk (restore, delete for good). Each test empties the trash before and
// after, and leaves no folder behind.
const folders: string[] = []

/** A new folder under the work folder holding `names`, each a small file. */
function folderWith(name: string, names: string[]): string {
  const dir = join(work, name)
  rmSync(dir, { recursive: true, force: true })
  mkdirSync(dir, { recursive: true })
  for (const n of names) writeFileSync(join(dir, n), 'x')
  folders.push(dir)
  return dir
}

async function post(page: Page, path: string, data: unknown) {
  const res = await page.request.post(path, { data, headers: { Origin: coreUrl } })
  expect(res.ok(), `${res.status()} ${await res.text()}`).toBe(true)
}

const deleteToTrash = (page: Page, paths: string[]) =>
  post(page, '/api/files/delete', { paths, forever: false })

test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await signIn(page)
  await post(page, '/api/files/trash/empty', {})
})

test.afterEach(async ({ page }) => {
  await post(page, '/api/files/trash/empty', {})
  for (const dir of folders.splice(0)) rmSync(dir, { recursive: true, force: true })
})

/** The files panel open at folder `dir`, its rows drawn. */
async function panelAt(page: Page, dir: string) {
  await page.getByTestId('files-button').click()
  await page.getByTestId('panel-path').fill(dir)
  await page.getByTestId('panel-path').press('Enter')
  await expect(page.getByTestId('tree-row').first()).toBeVisible()
}

async function openTrash(page: Page) {
  await page.getByTestId('panel-places').click()
  await page.getByTestId('place-trash').click()
  await expect(page.getByTestId('trash-title')).toBeVisible()
}

const trashRow = (page: Page, name: string): Locator =>
  page
    .getByTestId('trash-row')
    .filter({ has: page.getByTestId('trash-name').getByText(name, { exact: true }) })

test('going back to the tree finds it scrolled and opened as it was', async ({ page }) => {
  const names = Array.from({ length: 200 }, (_, i) => `f${String(i).padStart(3, '0')}.txt`)
  const dir = folderWith('trash-e2e-tree', names)
  mkdirSync(join(dir, 'sub'))
  for (const n of ['a.txt', 'b.txt', 'c.txt']) writeFileSync(join(dir, 'sub', n), 'x')
  await panelAt(page, dir)

  const sub = page.locator('[data-test=tree-row][aria-expanded]').first()
  await sub.getByTestId('tree-item').click()
  await expect(sub).toHaveAttribute('aria-expanded', 'true')
  const subPath = (await sub.getAttribute('data-path'))!

  const tree = page.getByTestId('tree')
  await tree.evaluate((el) => (el.scrollTop = 1400))
  await expect.poll(() => tree.evaluate((el) => el.scrollTop)).toBe(1400)
  const before = await tree.evaluate((el) => el.scrollTop)

  await openTrash(page)
  await expect(tree).toBeHidden()

  let readAgain = 0
  page.on('request', (r) => {
    const url = new URL(r.url())
    if (url.pathname === '/api/files/list' && url.searchParams.get('path') === subPath) readAgain++
  })
  await page.getByRole('button', { name: 'Back to files' }).click()
  await expect(tree).toBeVisible()
  await expect(page.getByTestId('trash')).toHaveCount(0)
  const after = await tree.evaluate((el) => el.scrollTop)
  expect(Math.abs(after - before)).toBeLessThanOrEqual(1)
  await tree.evaluate((el) => (el.scrollTop = 0))
  await expect(sub).toHaveAttribute('aria-expanded', 'true')
  await expect(sub).toHaveAttribute('data-path', subPath)
  // Nothing signals a request that is not sent: give one that was about to go out time to show.
  await page.waitForTimeout(500)
  expect(readAgain).toBe(0)
})

test('the list keeps its place when an item comes in above', async ({ page }) => {
  const names = Array.from({ length: 61 }, (_, i) => `t${String(i).padStart(2, '0')}.txt`)
  const dir = folderWith('trash-e2e-anchor', names)
  await deleteToTrash(page, names.slice(0, 60).map((n) => join(dir, n)))
  await panelAt(page, dir)
  await openTrash(page)
  await expect(page.getByTestId('trash-row').first()).toBeVisible()

  const list = page.getByTestId('trash-list')
  await list.evaluate((el) => (el.scrollTop = (el.scrollHeight - el.clientHeight) / 2))
  // The first row whose top is at or below the list's top, and where it is on screen.
  const firstInView = () =>
    list.evaluate((el) => {
      const top = el.getBoundingClientRect().top
      const rows = [...el.querySelectorAll<HTMLElement>('[data-test=trash-row]')]
        .map((r) => ({ id: r.dataset.id!, y: r.getBoundingClientRect().top }))
        .filter((r) => r.y >= top - 0.5)
        .sort((a, b) => a.y - b.y)
      return rows[0] ?? null
    })
  // Only the rows near the view are drawn, and those there now a moment after the scroll.
  await expect.poll(firstInView).not.toBeNull()
  const before = (await firstInView())!
  const height = await list.evaluate((el) => el.scrollHeight)

  // The new item goes on top, out of view: the list grown by its row says it was read.
  await deleteToTrash(page, [join(dir, names[60]!)])
  await expect.poll(() => list.evaluate((el) => el.scrollHeight)).toBeGreaterThan(height)
  const after = await list.evaluate((el, id) => {
    const row = el.querySelector<HTMLElement>(`[data-test=trash-row][data-id="${id}"]`)
    return row?.getBoundingClientRect().top ?? null
  }, before.id)
  expect(after).not.toBeNull()
  expect(Math.abs(after! - before.y)).toBeLessThanOrEqual(1)
})

test('restores to the disk, and deletes for good', async ({ page }) => {
  const dir = folderWith('trash-e2e-restore', ['keep.txt', 'gone.txt'])
  await deleteToTrash(page, [join(dir, 'keep.txt')])
  expect(existsSync(join(dir, 'keep.txt'))).toBe(false)
  await panelAt(page, dir)
  await openTrash(page)

  await trashRow(page, 'keep.txt').getByRole('button', { name: 'Restore' }).click()
  await expect.poll(() => existsSync(join(dir, 'keep.txt'))).toBe(true)
  await expect(trashRow(page, 'keep.txt')).toHaveCount(0)

  await deleteToTrash(page, [join(dir, 'gone.txt')])
  await expect(trashRow(page, 'gone.txt')).toHaveCount(1)
  await trashRow(page, 'gone.txt').getByRole('button', { name: 'Delete permanently' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toContainText("Delete gone.txt permanently? This can't be undone.")
  await dialog.getByRole('button', { name: 'Delete permanently' }).click()
  await expect(trashRow(page, 'gone.txt')).toHaveCount(0)
  expect(existsSync(join(dir, 'gone.txt'))).toBe(false)
})
