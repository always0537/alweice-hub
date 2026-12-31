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

const AGENT = 'e2e split'
const DIR = join(work, 'split-view-e2e')
const NOTE = join(DIR, 'note.txt')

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

  const editor = right.getByTestId('text-editor').locator('.cm-content')
  await expect(editor).toHaveText('first version')
  await left.getByTestId('chat-input').fill('count')
  await left.getByTestId('chat-input').press('Enter')
  await expect(left.getByTestId('items')).toContainText('word1')
  writeFileSync(NOTE, 'second version\n')
  await expect(editor).toHaveText('second version', { timeout: 1000 })
  await expect(left.getByTestId('items')).not.toContainText('word7')
  await expect(left.getByTestId('items')).toContainText('word7')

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
