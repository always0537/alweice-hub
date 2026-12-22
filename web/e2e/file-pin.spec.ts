import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Page } from '@playwright/test'
import { coreUrl, expect, signIn, test, work } from './helpers'

// The main file list's top and its pin (PRD-43) in a real browser: what only layout shows. Each
// test has a folder of its own under `work`, taken away after.

const ROW = 28
const SMALL = 50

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
