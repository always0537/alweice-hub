import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import {
  addAgent,
  coreUrl,
  expect,
  freshLog,
  removeAgents,
  signIn,
  startConversation,
  test,
  work,
  writeScript,
} from './helpers'

// The main area split into parts (PRD-42) in a real browser: a tab really dragged with the mouse,
// also over the frames of html previews; two parts that go on side by side; the sizes the browser
// lays out; and which part a press in a frame means, which only the browser tells.
const AGENT = 'e2e split'
const DIR = join(work, 'split-view-e2e')
const NOTE = join(DIR, 'note.txt')
/** It says when it was loaded, so that loading it again shows. */
const PAGE = `<!doctype html><html><body style="margin:0;height:100vh"><p id="at"></p>
<script>document.getElementById('at').textContent = String(performance.timeOrigin)</script></body></html>
`

test.beforeEach(() => {
  mkdirSync(DIR, { recursive: true })
})
test.afterEach(async () => {
  writeScript({})
  rmSync(DIR, { recursive: true, force: true })
  await removeAgents((name) => name === AGENT)
})

const partsOf = (page: Page) => page.locator('[data-part-box]')
const partWith = (page: Page, tab: string) =>
  partsOf(page).filter({ has: page.getByTestId('tab').filter({ hasText: tab }) })
const tabOf = (page: Page, name: string) => page.getByTestId('tab').filter({ hasText: name })

async function boxOf(of: Locator) {
  const box = await of.boundingBox()
  if (!box) throw new Error('it is not on the page')
  return box
}

/** Where the parts are, from left to right. */
async function widths(page: Page) {
  const boxes = await Promise.all((await partsOf(page).all()).map(boxOf))
  return boxes.sort((a, b) => a.x - b.x).map((b) => Math.round(b.width))
}

async function openFile(page: Page, path: string) {
  const res = await page.request.post('/api/files/link', {
    data: { machine: 'local', path },
    headers: { Origin: coreUrl, 'Content-Type': 'application/json' },
  })
  expect(res.ok(), `${res.status()} ${await res.text()}`).toBe(true)
  await page.goto(`/files/${((await res.json()) as { code: string }).code}`)
}

/** Drags the tab to a point of the content of a part, as shares of its width and height. */
async function dragTo(page: Page, tab: Locator, part: Locator, x: number, y: number) {
  const area = await boxOf(part.locator('[data-part-content]'))
  await tab.hover()
  await page.mouse.down()
  await page.mouse.move(area.x + area.width / 2, area.y + area.height / 2, { steps: 5 })
  await page.mouse.move(area.x + area.width * x, area.y + area.height * y, { steps: 5 })
  await expect(page.getByTestId('drop-mark')).toBeVisible()
  await page.mouse.up()
  await expect(page.getByTestId('drop-mark')).toHaveCount(0)
  await expect(page.getByTestId('part-cover')).toHaveCount(0)
}

test('a conversation and a file go on side by side', async ({ page }) => {
  const text = (delta: string) => ({ type: 'text', data: { messageId: 'm1', delta } })
  const words = Array.from({ length: 8 }, (_, i) => [text(`word${i} `), { delayMs: 500 }]).flat()
  writeScript({
    log: freshLog('split-view'),
    live: {
      prompts: [
        { match: 'count', steps: [...words, { type: 'turn_ended', data: { reason: 'done' } }] },
        { steps: [{ type: 'turn_ended', data: { reason: 'done' } }] },
      ],
    },
  })
  writeFileSync(NOTE, 'first version\n')
  await page.setViewportSize({ width: 1280, height: 800 })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await startConversation(page, work, 'hello')
  await expect(page.getByTestId('tab')).toHaveCount(1)
  await openFile(page, NOTE)
  await expect(page.getByTestId('tab')).toHaveCount(2)

  await dragTo(page, tabOf(page, 'note.txt'), partsOf(page), 0.9, 0.5)
  await expect(partsOf(page)).toHaveCount(2)
  const right = partWith(page, 'note.txt')
  const left = partsOf(page).filter({ has: page.getByTestId('chat-input') })
  expect(await widths(page)).toEqual([500, 500])
  expect((await boxOf(left)).x).toBeLessThan((await boxOf(right)).x)

  // The answer goes on in one while the other shows the file written again.
  const editor = right.getByTestId('text-editor').locator('.cm-content')
  await expect(editor).toHaveText('first version')
  await left.getByTestId('chat-input').fill('count')
  await left.getByTestId('chat-input').press('Enter')
  await expect(left.getByTestId('items')).toContainText('word1')
  writeFileSync(NOTE, 'second version\n')
  await expect(editor).toHaveText('second version', { timeout: 1000 })
  await expect(left.getByTestId('items')).not.toContainText('word7')
  await expect(left.getByTestId('items')).toContainText('word7')

  // The line between them stops where the file is as narrow as it gets, then stays there.
  const line = await boxOf(page.getByTestId('part-divider'))
  await page.mouse.move(line.x + line.width / 2, 400)
  await page.mouse.down()
  await page.mouse.move(1270, 400, { steps: 5 })
  await page.mouse.up()
  expect(await widths(page)).toEqual([680, 320])
  await page.reload()
  await expect(partsOf(page)).toHaveCount(2)
  expect(await widths(page)).toEqual([680, 320])
  await expect(editor).toHaveText('second version')

  await page.setViewportSize({ width: 700, height: 800 })
  await expect(partsOf(page)).toHaveCount(1)
  await expect(page.getByTestId('narrow-bar')).toBeVisible()
  await page.setViewportSize({ width: 1280, height: 800 })
  await expect(partsOf(page)).toHaveCount(2)
  await expect.poll(() => widths(page)).toEqual([680, 320])
})

test('html previews are dragged over, pressed and never loaded again', async ({ page }) => {
  for (const name of ['one', 'two', 'three']) writeFileSync(join(DIR, `${name}.html`), PAGE)
  await page.setViewportSize({ width: 1400, height: 800 })
  await signIn(page)
  for (const name of ['one', 'two', 'three']) await openFile(page, join(DIR, `${name}.html`))
  await expect(page.getByTestId('tab')).toHaveCount(3)

  await dragTo(page, tabOf(page, 'two.html'), partsOf(page), 0.9, 0.5)
  await tabOf(page, 'one.html').click()
  const loadedIn = (tab: string) =>
    partWith(page, tab).frameLocator('[data-test=html-frame]').locator('#at').textContent()
  const before = [await loadedIn('one.html'), await loadedIn('two.html')]
  // Over the frame of one, into that of the other.
  await dragTo(page, tabOf(page, 'three.html'), partWith(page, 'two.html'), 0.5, 0.9)
  await expect(partsOf(page)).toHaveCount(3)
  expect([await loadedIn('one.html'), await loadedIn('two.html')]).toEqual(before)

  const isCurrent = (tab: string) =>
    expect(partWith(page, tab).getByTestId('tab-bar')).toHaveAttribute('data-current-part')
  await isCurrent('three.html')
  for (const tab of ['one.html', 'two.html', 'three.html', 'one.html']) {
    await partWith(page, tab).getByTestId('html-frame').click()
    await isCurrent(tab)
  }
})
