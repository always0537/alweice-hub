import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator, Page, WebSocketRoute } from '@playwright/test'
import { expect, signIn, test, work } from './helpers'

// The transfers list (PRD-39 C6) in a real browser: what only layout shows, the tree kept as it
// was behind the list, and the list and the panel keeping their place as transfers change. The
// core has no second machine here: the list is a fixed one the page is given in place of the
// core's (`page.route`), and its changes are events put into the page's own event connection to
// the core (`routeWebSocket`), with numbers far above the core's own.

interface Row {
  id: string
  state: string
  doneBytes: number
  [key: string]: unknown
}

const transfer = (id: string, over: Partial<Row> = {}): Row => ({
  id,
  op: 'copy',
  from: 'm-41',
  to: 'local',
  dest: '/in',
  name: `data-${id}`,
  count: 1,
  state: 'running',
  wait: null,
  files: 10,
  doneFiles: 1,
  bytes: 10_485_760,
  doneBytes: 1_048_576,
  speed: 1_048_576,
  eta: 9,
  failed: 0,
  at: 1,
  ended: null,
  ...over,
})

/** What the page is given for `GET /api/transfers`, also when it reads the list again. */
let listed: Row[] = []
let socket: WebSocketRoute | null = null
let seq = 1_000_000
const folders: string[] = []

async function changed(t: Row) {
  const at = listed.findIndex((x) => x.id === t.id)
  listed = at === -1 ? [t, ...listed] : listed.map((x, i) => (i === at ? t : x))
  expect(socket).not.toBeNull()
  socket!.send(
    JSON.stringify({
      type: 'transfers.changed',
      seq: ++seq,
      machine: 'local',
      session: null,
      data: { transfer: t },
    }),
  )
}

test.beforeEach(async ({ page }) => {
  listed = []
  socket = null
  await page.setViewportSize({ width: 1280, height: 800 })
  // Before signing in: the first reading of the list and the first connection are the page's.
  await page.route('**/api/transfers', (route) => route.fulfill({ json: { transfers: listed } }))
  await page.route('**/api/transfers/*/results', (route) =>
    route.fulfill({
      json: { items: [{ rel: 'a/train.log', error: { code: 'CHANGED', message: 'changed' } }] },
    }),
  )
  await page.routeWebSocket(/\/api\/events/, (ws) => {
    ws.connectToServer()
    socket = ws
  })
  await signIn(page)
})

test.afterEach(() => {
  for (const dir of folders.splice(0)) rmSync(dir, { recursive: true, force: true })
})

/** A new folder under the work folder holding 200 small files and folder `sub` with 3. */
function bigFolder(name: string): string {
  const dir = join(work, name)
  rmSync(dir, { recursive: true, force: true })
  mkdirSync(join(dir, 'sub'), { recursive: true })
  for (let i = 0; i < 200; i++) {
    writeFileSync(join(dir, `f${String(i).padStart(3, '0')}.txt`), 'x')
  }
  for (const n of ['a.txt', 'b.txt', 'c.txt']) writeFileSync(join(dir, 'sub', n), 'x')
  folders.push(dir)
  return dir
}

/** The files panel open at `bigFolder` `dir`, its rows drawn: not those of the folder before. */
async function panelAt(page: Page, dir: string) {
  await page.getByTestId('files-button').click()
  await page.getByTestId('panel-path').fill(dir)
  await page.getByTestId('panel-path').press('Enter')
  await expect(page.getByTestId('tree-row').filter({ hasText: 'f000.txt' })).toBeVisible()
}

async function openList(page: Page) {
  await page.getByTestId('transfers-button').click()
  await expect(page.getByTestId('transfers-title')).toBeVisible()
}

/** The first row whose top is at or below the list's top, and where it is on screen. */
const firstInView = (list: Locator) =>
  list.evaluate((el) => {
    const top = el.getBoundingClientRect().top
    const rows = [...el.querySelectorAll<HTMLElement>('[data-test=transfer-row]')]
      .map((r) => ({ id: r.dataset.id!, y: r.getBoundingClientRect().top }))
      .filter((r) => r.y >= top - 0.5)
      .sort((a, b) => a.y - b.y)
    return rows[0]!
  })

const rowTop = (list: Locator, id: string) =>
  list.evaluate((el, id) => {
    const row = el.querySelector<HTMLElement>(`[data-test=transfer-row][data-id="${id}"]`)
    return row?.getBoundingClientRect().top ?? null
  }, id)

test('going back to the tree finds it scrolled and opened as it was', async ({ page }) => {
  const dir = bigFolder('transfers-e2e-tree')
  await panelAt(page, dir)
  const sub = page.locator('[data-test=tree-row][aria-expanded]').first()
  await sub.getByTestId('tree-item').click()
  await expect(sub).toHaveAttribute('aria-expanded', 'true')
  // Its files, once read, take the place of one row that says so: below them, the tree scrolls by
  // the difference to stay where it is.
  await expect(page.getByTestId('tree-row').filter({ hasText: 'c.txt' })).toBeVisible()
  const subPath = (await sub.getAttribute('data-path'))!

  const tree = page.getByTestId('tree')
  await tree.evaluate((el) => (el.scrollTop = 1400))
  await expect.poll(() => tree.evaluate((el) => el.scrollTop)).toBe(1400)

  await openList(page)
  await expect(tree).toBeHidden()
  let readAgain = 0
  page.on('request', (r) => {
    const url = new URL(r.url())
    if (url.pathname === '/api/files/list' && url.searchParams.get('path') === subPath) readAgain++
  })
  await page.getByRole('button', { name: 'Back to files' }).click()
  await expect(tree).toBeVisible()
  await expect(page.getByTestId('transfers')).toHaveCount(0)
  expect(Math.abs((await tree.evaluate((el) => el.scrollTop)) - 1400)).toBeLessThanOrEqual(1)
  // Only the rows in view are drawn: back at the top to see the folder's.
  await tree.evaluate((el) => (el.scrollTop = 0))
  await expect(sub).toHaveAttribute('aria-expanded', 'true')
  // Nothing signals a request that is not sent: give one that was about to go out time to show.
  await page.waitForTimeout(500)
  expect(readAgain).toBe(0)
})

test('the list keeps its place: Details, progress, and a transfer added on top', async ({
  page,
}) => {
  // Every other one finished with Details, the others running.
  listed = Array.from({ length: 40 }, (_, i) =>
    transfer(`T${String(i).padStart(2, '0')}`, i % 2 === 0 ? {} : { state: 'failed', failed: 1 }),
  )
  await page.getByTestId('files-button').click()
  await openList(page)
  const list = page.getByTestId('transfers-list')
  await expect(page.getByTestId('transfer-row').first()).toBeVisible()
  await list.evaluate((el) => (el.scrollTop = Math.round((el.scrollHeight - el.clientHeight) / 2)))
  const scrolled = await list.evaluate((el) => el.scrollTop)
  expect(scrolled).toBeGreaterThan(0)

  // Details of a row in view, closed: the focus back on its Details, the list where it was.
  const first = await firstInView(list)
  const inView = listed.slice(listed.findIndex((t) => t.id === first.id))
  const rowOf = (id: string) => list.locator(`[data-test=transfer-row][data-id="${id}"]`)
  const finished = inView.find((t) => t.state === 'failed')!
  const details = rowOf(finished.id).getByTestId('transfer-details')
  await details.click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toContainText('train.log — changed while copying')
  await dialog.getByRole('button', { name: 'Close' }).click()
  await expect(dialog).toHaveCount(0)
  await expect(details).toBeFocused()
  expect(await list.evaluate((el) => el.scrollTop)).toBe(scrolled)

  // Progress for a row in view: nothing moves.
  const running = inView.find((t) => t.state === 'running')!
  const at = await rowTop(list, running.id)
  await changed({ ...running, doneBytes: 5_242_880 })
  await expect(rowOf(running.id).getByTestId('transfer-progress')).toContainText('5.0 MB / 10.0 MB · 50%')
  expect(await list.evaluate((el) => el.scrollTop)).toBe(scrolled)
  expect(await rowTop(list, running.id)).toBe(at)

  // A new one on top, out of view: the first row in view stays where it is on screen.
  const before = await firstInView(list)
  const height = await list.evaluate((el) => el.scrollHeight)
  await changed(transfer('NEW', { state: 'queued' }))
  await expect.poll(() => list.evaluate((el) => el.scrollHeight)).toBeGreaterThan(height)
  const after = await rowTop(list, before.id)
  expect(after).not.toBeNull()
  expect(Math.abs(after! - before.y)).toBeLessThanOrEqual(1)
})

test('the count coming and going does not move the tree', async ({ page }) => {
  const dir = bigFolder('transfers-e2e-count')
  await panelAt(page, dir)
  const button = page.getByTestId('transfers-button')
  await expect(button).toHaveAccessibleName('Transfers')
  const tree = page.getByTestId('tree')
  const top = () => tree.evaluate((el) => el.getBoundingClientRect().top)
  const before = await top()

  await changed(transfer('T1'))
  await expect(button).toHaveAccessibleName('Transfers 1')
  await expect(button).toHaveText('1')
  expect(await top()).toBe(before)

  await changed(transfer('T1', { state: 'done' }))
  await expect(button).toHaveAccessibleName('Transfers')
  expect(await top()).toBe(before)
})
