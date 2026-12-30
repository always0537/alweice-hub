import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import { coreUrl, expect, sidebarOf, signIn, test, work } from './helpers'

// Several file lists side by side (PRD-43) in a real browser: what only layout shows. Each test has
// a folder of its own under `work`, taken away after.

let folder = ''

test.beforeEach(({}, info) => {
  folder = join(work, `lists-${info.testId}`)
  rmSync(folder, { recursive: true, force: true })
  mkdirSync(folder, { recursive: true })
  for (let i = 0; i < 50; i++) writeFileSync(join(folder, `f${String(i).padStart(2, '0')}`), 'x')
})

test.afterEach(() => {
  rmSync(folder, { recursive: true, force: true })
})

const lists = (page: Page) => page.getByTestId('file-pane')
const columns = (page: Page) => page.getByTestId('files-columns')
const scrollLeftOf = (page: Page) => columns(page).evaluate((el) => el.scrollLeft)

async function boxOf(locator: Locator) {
  const box = await locator.boundingBox()
  if (!box) throw new Error('not drawn')
  return { ...box, right: box.x + box.width }
}

/** Signed in, on a file's tab, the main list at the test's folder, `added` more beside it. */
async function openLists(page: Page, width: number, added: number) {
  await page.setViewportSize({ width, height: 800 })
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
  await expect(page.getByTestId('tree').getByText('f00', { exact: true })).toBeVisible()
  for (let i = 0; i < added; i++) {
    await page.getByTestId('panel-new').click()
    await expect(lists(page)).toHaveCount(i + 2)
  }
}

test('lists that do not fit scroll sideways, and the main area keeps its room (V21)', async ({
  page,
}) => {
  await openLists(page, 1280, 3)
  const area = page.getByTestId('right-panel')
  const inView = async (list: Locator) => {
    const [l, a] = [await boxOf(list), await boxOf(area)]
    return l.x >= a.x - 1 && l.right <= a.right + 1
  }
  await expect.poll(() => inView(lists(page).last())).toBe(true)
  expect((await boxOf(area)).width).toBeLessThan(4 * 280)
  expect((await boxOf(page.getByTestId('content'))).width).toBeGreaterThanOrEqual(480)
  await expect(sidebarOf(page)).toBeVisible()

  // The bottom, given something to show, stays while the lists scroll.
  const footer = page.getByTestId('panel-footer')
  await footer.evaluate((el) => (el.style.minHeight = '20px'))
  const before = await boxOf(footer)
  const end = await scrollLeftOf(page)
  expect(end).toBeGreaterThan(0)
  await columns(page).hover()
  await page.mouse.wheel(-3000, 0)
  await expect.poll(() => scrollLeftOf(page)).toBe(0)
  expect(await inView(lists(page).first())).toBe(true)
  expect(await boxOf(footer)).toEqual(before)
  expect(before.width).toBeGreaterThan(500)

  // Behind the transfers, no list loses its place.
  const lastTree = lists(page).last().getByTestId('tree')
  await lastTree.evaluate((el) => (el.scrollTop = 283))
  await page.getByTestId('transfers-button').click()
  await expect(columns(page)).toBeHidden()
  await expect(area).toHaveCSS('border-left-width', '1px')
  await page.getByTestId('transfers-back').click()
  await expect(columns(page)).toBeVisible()
  await expect(page.getByTestId('transfers-button')).toBeFocused()
  await expect.poll(() => lastTree.evaluate((el) => el.scrollTop)).toBe(283)
  expect(await scrollLeftOf(page)).toBe(0)

  // The window narrower: the panel gives way first, and closes only below 220.
  for (const [width, left] of [
    [1100, 340],
    [1000, 240],
    [980, 220],
  ] as const) {
    await page.setViewportSize({ width, height: 800 })
    await expect.poll(async () => (await boxOf(area)).width).toBe(left)
    await expect(sidebarOf(page)).toBeVisible()
  }
  await page.setViewportSize({ width: 979, height: 800 })
  await expect(area).toHaveCount(0)
  await expect(sidebarOf(page)).toBeVisible()
  await page.getByTestId('files-button').click()
  await expect(lists(page)).toHaveCount(4)
})

test('the edge dragged follows the pointer, the right edge of its list staying (V21a)', async ({
  page,
}) => {
  await openLists(page, 1280, 3)
  const last = lists(page).last()
  const handle = last.getByTestId('pane-resize')

  /** Drags the edge by each of `steps` in turn, from where it was. */
  async function drag(steps: number[]) {
    const right = (await boxOf(last)).right
    const at = await boxOf(handle)
    const x = at.x + 2
    await page.mouse.move(x, 400)
    await page.mouse.down()
    for (const by of steps) {
      await page.mouse.move(x + by, 400)
      await expect
        .poll(async () => Math.abs((await boxOf(handle)).x - (at.x + by)))
        .toBeLessThanOrEqual(2)
      expect(Math.abs((await boxOf(last)).right - right)).toBeLessThanOrEqual(0.5)
    }
    await page.mouse.up()
  }

  await columns(page).evaluate((el) => (el.scrollLeft = el.scrollWidth))
  await drag([-20, -40, -60, -50, -40, -30])
  expect((await boxOf(last)).width).toBe(310)

  // Where they fit, the panel itself grows and shrinks.
  await page.setViewportSize({ width: 2000, height: 800 })
  await expect.poll(() => columns(page).evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0)
  await drag([-20, -40, -60, -30])
  expect((await boxOf(last)).width).toBe(340)
})

for (const added of [0, 1]) {
  for (const view of ['transfers', 'trash'] as const) {
    test(`the panel's edge is dragged with the ${view} open, ${added} added lists`, async ({
      page,
    }) => {
      await openLists(page, 2000, added)
      const area = page.getByTestId('right-panel')
      const widthOf = async () => (await boxOf(area)).width
      const all = 280 * (added + 1)
      await expect.poll(widthOf).toBe(all)
      if (view === 'transfers') await page.getByTestId('transfers-button').click()
      else {
        await lists(page).first().getByTestId('panel-places').click()
        await lists(page).first().getByTestId('place-trash').click()
      }
      await expect(page.getByTestId(`${view}-title`)).toBeVisible()

      const drag = async (by: number) => {
        const x = (await boxOf(area)).x + 3
        await page.mouse.move(x, 400)
        await page.mouse.down()
        await page.mouse.move(x + by, 400, { steps: 4 })
        await page.mouse.up()
      }
      await drag(-60)
      await expect.poll(widthOf).toBe(all + 60)
      await drag(40)
      await expect.poll(widthOf).toBe(all + 20)

      await page.getByTestId(`${view}-back`).click()
      await expect(page.getByTestId('tree').first()).toBeVisible()
      expect(await widthOf()).toBe(all + 20)
      if (added) expect((await boxOf(lists(page).last())).width).toBe(280)
    })
  }
}

test('the top of a list keeps to three rows at 280px and to the list at 220px', async ({
  page,
}) => {
  await openLists(page, 1280, 1)
  const [main, last] = [lists(page).first(), lists(page).last()]
  // Something copied, so that Paste is there too.
  await main.getByTestId('tree-item').filter({ hasText: 'f00' }).click({ modifiers: ['Control'] })
  await main.locator('[data-test=selection-bar] [data-action=copy]').click()

  /** The buttons and the path of a list's top, how many lines each row takes, and its machine. */
  const topOf = (list: Locator) =>
    list.getByTestId('panel-top').evaluate((top) => {
      const drawn = (el: Element) =>
        [...el.querySelectorAll<HTMLElement>('button, input')].filter((b) => b.offsetParent !== null)
      const { left, right } = top.getBoundingClientRect()
      return {
        // The drives are this computer's own: only Windows has them.
        names: drawn(top)
          .map((b) => b.dataset.action ?? b.dataset.test ?? 'machine')
          .filter((name) => name !== 'panel-drive'),
        outside: drawn(top)
          .filter((b) => {
            const box = b.getBoundingClientRect()
            return box.left < left || box.right > right
          })
          .map((b) => b.dataset.action ?? b.dataset.test),
        lines: [...top.querySelectorAll('[data-test=panel-top-row]')].map((row) => {
          const boxes = drawn(row).map((b) => b.getBoundingClientRect())
          const first = Math.min(...boxes.map((b) => b.bottom))
          return boxes.some((b) => b.top >= first) ? 'wrapped' : 'one line'
        }),
        machine: top.querySelector('[data-test=panel-machine]')!.getBoundingClientRect().width,
      }
    })
  const row3 = ['panel-places', 'upload', 'upload-more', 'new-folder', 'paste-root']
  const names = {
    main: ['machine', 'panel-pin', 'panel-new', 'panel-up', 'panel-path', ...row3, 'transfers-button'],
    last: ['machine', 'panel-close', 'panel-up', 'panel-path', ...row3],
  }
  const oneLine = ['one line', 'one line', 'one line']
  await expect(last.locator('[data-action=paste-root]')).toBeVisible()
  for (const [list, expected] of [
    [main, names.main],
    [last, names.last],
  ] as const) {
    // The panel's own edge takes 1px of the main one.
    expect((await boxOf(list)).width).toBeLessThanOrEqual(280)
    expect(await topOf(list)).toMatchObject({ names: expected, outside: [], lines: oneLine })
  }

  await last.getByTestId('pane-resize').press('Home')
  await expect.poll(async () => (await boxOf(last)).width).toBe(220)
  const added = await topOf(last)
  expect(added).toMatchObject({ names: names.last, outside: [] })
  expect(added.machine).toBeGreaterThanOrEqual(96)

  // The main list alone, at its narrowest.
  await last.getByTestId('panel-close').click()
  await expect(lists(page)).toHaveCount(1)
  await page.getByTestId('right-resize').press('Home')
  await expect.poll(async () => (await boxOf(main)).width).toBeLessThanOrEqual(220)
  const alone = await topOf(main)
  expect(alone).toMatchObject({ names: names.main, outside: [] })
  expect(alone.machine).toBeGreaterThanOrEqual(96)
})

test('a file dragged from one list to another says Move on the way, and is moved', async ({
  page,
}) => {
  const sub = join(folder, 'sub')
  mkdirSync(sub)
  writeFileSync(join(sub, 'there'), 'x')
  await openLists(page, 1280, 1)
  const [main, added] = [lists(page).first(), lists(page).last()]
  await added.getByTestId('panel-path').fill(sub)
  await added.getByTestId('panel-path').press('Enter')
  const there = added.getByTestId('tree-row').filter({ hasText: 'there' })
  await expect(there).toBeVisible()

  const middleOf = async (locator: Locator) => {
    const box = await boxOf(locator)
    return [box.x + box.width / 2, box.y + box.height / 2] as const
  }
  const f03 = page.getByTestId('tree-row').filter({ hasText: 'f03' })
  await page.mouse.move(...(await middleOf(f03)))
  await page.mouse.down()
  await page.mouse.move(...(await middleOf(there)), { steps: 5 })
  await expect(page.getByTestId('drop-hint')).toHaveText('Move')
  await page.mouse.up()

  await expect(added.getByTestId('tree-row').filter({ hasText: 'f03' })).toBeVisible()
  await expect(main.getByTestId('tree-row').filter({ hasText: 'f03' })).toHaveCount(0)
  await expect(page.getByTestId('drop-hint')).toHaveCount(0)
  expect(existsSync(join(sub, 'f03'))).toBe(true)
  expect(existsSync(join(folder, 'f03'))).toBe(false)
})
