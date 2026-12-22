import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import { coreUrl, expect, password, sidebarOf, signIn, test, work } from './helpers'

// The main file list's top and its pin (PRD-43) in a real browser: what only layout shows. Each
// test has a folder of its own under `work`, taken away after.

const ROW = 28
const SMALL = 50
/** More than the core gives at once (2000). */
const BIG = 2100

let folder = ''

test.beforeEach(async ({ page }, info) => {
  folder = join(work, `pin-${info.testId}`)
  rmSync(folder, { recursive: true, force: true })
  mkdirSync(folder, { recursive: true })
  for (let i = 0; i < SMALL; i++) writeFileSync(join(folder, `f${String(i).padStart(2, '0')}`), 'x')
  await page.setViewportSize({ width: 1280, height: 800 })
})

test.afterEach(() => {
  rmSync(folder, { recursive: true, force: true })
})

const treeOf = (page: Page) => page.getByTestId('tree')
const scrollTopOf = (page: Page) => treeOf(page).evaluate((el) => el.scrollTop)

/** Signed in, on a file's tab, the files panel open at the test's folder. */
async function openFolder(page: Page) {
  await signIn(page)
  const res = await page.request.post('/api/files/link', {
    data: { machine: 'local', path: join(folder, 'f00') },
    headers: { Origin: coreUrl, 'Content-Type': 'application/json' },
  })
  const { code } = (await res.json()) as { code: string }
  await page.goto(`/files/${code}`)
  await page.getByTestId('files-button').click()
  await page.getByTestId('panel-path').fill(folder)
  await page.getByTestId('panel-path').press('Enter')
  await expect(treeOf(page).getByText('f00', { exact: true })).toBeVisible()
}

/** What is wrong with the buttons beside the machine list, and that list's width. */
const topOf = (page: Page) =>
  page.getByTestId('panel-pin').evaluate((pin) => {
    const row = pin.parentElement!
    const right = row.closest('[data-test=right-panel]')!.getBoundingClientRect().right
    const buttons = [...row.querySelectorAll('button')].filter((b) => b.offsetParent !== null)
    const wrong: string[] = []
    const boxes = buttons.map((b) => ({
      name: b.dataset.test ?? b.id,
      el: b,
      box: b.getBoundingClientRect(),
    }))
    for (const [i, { name, el, box }] of boxes.entries()) {
      if (box.right > right) wrong.push(`${name} past the edge`)
      const hit = document.elementFromPoint((box.left + box.right) / 2, (box.top + box.bottom) / 2)
      if (!el.contains(hit)) wrong.push(`${name} covered`)
      for (const other of boxes.slice(i + 1)) {
        const o = other.box
        const across = Math.min(box.right, o.right) - Math.max(box.left, o.left)
        const down = Math.min(box.bottom, o.bottom) - Math.max(box.top, o.top)
        // Upload and its arrow are drawn as one button, sharing 1px.
        if (across > 1 && down > 1) {
          wrong.push(`${name} over ${other.name}`)
        }
      }
    }
    const machine = row.querySelector('[data-test=panel-machine] button')!.getBoundingClientRect()
    return { wrong, names: boxes.map((b) => b.name), machine: machine.width }
  })

test('the buttons at the top wrap where they do not fit, the tree staying where it is (V9a)', async ({
  page,
}) => {
  await openFolder(page)
  const resize = page.getByTestId('right-resize')
  const panel = page.getByTestId('right-panel')
  const treeHeight = () => treeOf(page).evaluate((el) => el.clientHeight)
  const top = 10 * ROW + 9
  const heights: number[] = []
  for (const [width, set] of [
    [480, () => resize.press('End')],
    [280, () => resize.dblclick()],
    [220, () => resize.press('Home')],
  ] as const) {
    await set()
    await expect.poll(async () => (await panel.boundingBox())?.width).toBe(width)
    if (heights.length === 0) await treeOf(page).evaluate((el, to) => (el.scrollTop = to), top)
    const { wrong, names, machine } = await topOf(page)
    expect(wrong, `${width}px`).toEqual([])
    expect(names).toEqual(expect.arrayContaining(['panel-places', 'transfers-button', 'panel-pin']))
    expect(machine).toBeGreaterThanOrEqual(96)
    expect(Math.abs((await scrollTopOf(page)) - top)).toBeLessThanOrEqual(1)
    heights.push(await treeHeight())
  }
  // One line at 480px, more below: the tree gave the room.
  expect(heights[1]).toBeLessThan(heights[0]!)
  expect(heights[2]).toBeLessThan(heights[0]!)
})

/** The name of the row drawn at the top edge of the tree. */
const firstRowOf = (page: Page) =>
  treeOf(page).evaluate((el) => {
    const box = el.getBoundingClientRect()
    const at = document.elementFromPoint(box.left + 60, box.top + 2)
    return at?.closest('[data-test=tree-row]')?.querySelector('[data-test=tree-name]')?.textContent
  })

test('a pinned list comes back scrolled as it was: unlocked, reopened, after the transfers (V17)', async ({
  page,
}) => {
  mkdirSync(join(folder, 'big'))
  for (let i = 0; i < BIG; i++) writeFileSync(join(folder, 'big', `b${String(i).padStart(4, '0')}`), '')
  await openFolder(page)
  const heightOf = () => treeOf(page).evaluate((el) => el.scrollHeight)
  await treeOf(page).getByText('big', { exact: true }).click()
  // `big`, its first 2000 files, "Loading…" and the files beside it; then all of them.
  await expect.poll(heightOf).toBe((1 + 2000 + 1 + SMALL) * ROW)
  await treeOf(page).evaluate((el, top) => (el.scrollTop = top), 2000 * ROW - 100)
  await expect.poll(heightOf).toBe((1 + BIG + SMALL) * ROW)

  await page.getByTestId('panel-pin').click()
  // Into the files below `big`, a part of a row over the edge.
  const top = (1 + BIG + 10) * ROW + 9
  await treeOf(page).evaluate((el, to) => (el.scrollTop = to), top)
  const there = async () => {
    await expect
      .poll(async () => Math.abs((await scrollTopOf(page)) - top), { timeout: 15_000 })
      .toBeLessThanOrEqual(1)
    await expect.poll(() => firstRowOf(page)).toBe('f10')
  }
  await there()

  await sidebarOf(page).getByTestId('lock-now').click()
  await expect(treeOf(page)).toHaveCount(0)
  await page.getByTestId('lock-password').fill(password)
  await page.getByTestId('lock-unlock').click()
  await there()

  await page.getByTestId('files-button').click()
  await expect(treeOf(page)).toHaveCount(0)
  await page.getByTestId('files-button').click()
  await there()

  await page.getByTestId('transfers-button').click()
  await expect(treeOf(page)).toBeHidden()
  await page.getByTestId('transfers-back').click()
  await expect(treeOf(page)).toBeVisible()
  await there()
})
