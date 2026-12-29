// System prompt of Settings (PRD-65) in a real browser: where a long text is scrolled to, Escape, what
// is typed across a reload, and small screens. Everything else is in tests/system-prompt.test.ts.
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Browser, Locator, Page } from '@playwright/test'
import {
  addAgent,
  coreUrl,
  expect,
  home,
  openSettings,
  removeAgents,
  sidebarOf,
  signIn,
  test,
} from './helpers'

const FIRST = 'first'
const LONG = 'the agent with a name of forty letters .'
const FILES = ['.claude', '.claude-e2e'].map((folder) => join(home, folder, 'CLAUDE.md'))

// Each line that says something has a number of its own.
const words = '結論必須是能自己驗證真假的具體陳述，做不到就明說是推測，不要用無法判定的說法充當結論。'
let count = 0
const line = (repeat = 1) => `第 ${++count} 條：${words.repeat(repeat)}`
const section = (n: number) => [
  `## 第 ${++count} 條：說明 ${n}`,
  '',
  ...Array.from({ length: 6 }, (_, i) => `- ${line(1 + (i % 3))}`),
  '',
  line(6),
  '',
  line(),
  line(),
  line(),
  '',
  '```',
  ...Array.from({ length: 8 }, () => `第 ${++count} 條`),
  '```',
  '',
]
const TEXT = ['# 規則', '', ...Array.from({ length: 6 }, (_, n) => section(n)).flat()].join('\r\n')

test.beforeEach(() => {
  for (const file of FILES) {
    mkdirSync(join(file, '..'), { recursive: true })
    writeFileSync(file, TEXT)
  }
})
test.afterEach(async () => {
  await removeAgents((name) => name === FIRST || name === LONG)
  for (const file of FILES) rmSync(file, { force: true })
})

/** Signed in with both agents, and the page shown. */
async function start(page: Page) {
  await signIn(page)
  await addAgent(page, '', FIRST)
  await addAgent(page, join(home, '.claude-e2e'), LONG)
  const dialog = await openSettings(page, 'systemPrompt')
  await expect(dialog.getByTestId('prompt-reader')).toContainText('第 1 條')
  return dialog
}

type View = 'read' | 'edit'
const scrollerOf = (dialog: Locator, view: View) =>
  view === 'read'
    ? dialog.getByTestId('prompt-reader')
    : dialog.getByTestId('prompt-editor').locator('.cm-scroller')

/** The numbers of the lines seen, from the top; one of which no more than an edge shows is not. */
const seen = (dialog: Locator, view: View) =>
  scrollerOf(dialog, view).evaluate((scroller) => {
    const { top, bottom } = scroller.getBoundingClientRect()
    const range = document.createRange()
    const found: number[] = []
    const texts = document.createTreeWalker(scroller, NodeFilter.SHOW_TEXT)
    while (texts.nextNode()) {
      const n = /第 (\d+) 條/.exec(texts.currentNode.textContent ?? '')
      if (!n) continue
      // A code block is one text with a number on each line.
      const all = [...texts.currentNode.textContent!.matchAll(/第 (\d+) 條[^\n]*/g)]
      for (const one of all) {
        range.setStart(texts.currentNode, one.index)
        range.setEnd(texts.currentNode, one.index + one[0].length)
        const box = range.getBoundingClientRect()
        if (box.bottom > top + 3 && box.top < bottom - 3) found.push(Number(one[1]))
      }
    }
    return found
  })
const topOf = async (dialog: Locator, view: View) => (await seen(dialog, view))[0]
const see = (dialog: Locator, view: View) => dialog.getByTestId(`prompt-view-${view}`).click()
/** Scrolls until `n` is at the top, `into` px of it gone. */
async function scrollTo(dialog: Locator, view: View, n: number, into: number) {
  await scrollerOf(dialog, view).evaluate(
    (scroller, [n, into]) => {
      const texts = document.createTreeWalker(scroller, NodeFilter.SHOW_TEXT)
      while (texts.nextNode()) {
        const at = texts.currentNode.textContent!.indexOf(`第 ${n} 條`)
        if (at < 0) continue
        const range = document.createRange()
        range.setStart(texts.currentNode, at)
        range.setEnd(texts.currentNode, at + 1)
        const { top } = range.getBoundingClientRect()
        scroller.scrollTop += top - scroller.getBoundingClientRect().top + into!
        return
      }
      throw new Error(`${n} is not there`)
    },
    [n, into],
  )
  await expect.poll(() => topOf(dialog, view)).toBe(n)
}

test('a long text: only it scrolls, and what is at the top stays in sight (V31)', async ({ page }) => {
  const dialog = await start(page)
  const reader = scrollerOf(dialog, 'read')
  for (const box of [dialog.getByTestId('settings-content'), dialog, page.locator('html')]) {
    const [all, shown] = await box.evaluate((el) => [el.scrollHeight, el.clientHeight])
    expect(all).toBeLessThanOrEqual(shown!)
  }
  await reader.hover()
  await page.mouse.wheel(0, 400)
  await expect.poll(() => reader.evaluate((el) => el.scrollTop)).toBeGreaterThan(0)

  // In an item, deep in a long paragraph, in one of three lines, and in a code block.
  for (const [n, into] of [
    [40, 5],
    [46, 60],
    [48, 4],
    [55, 6],
  ] as const) {
    await scrollTo(dialog, 'read', n, into)
    await see(dialog, 'edit')
    await expect.poll(() => seen(dialog, 'edit')).toContain(n)
    const first = await topOf(dialog, 'edit')
    for (let i = 0; i < 2; i++) {
      await dialog.page().getByTestId('prompt-bigger').click()
      await expect.poll(() => seen(page.locator('dialog'), 'edit')).toContain(n)
    }
    for (let i = 0; i < 5; i++) {
      await see(dialog, 'read')
      await expect.poll(() => seen(dialog, 'read')).toContain(n)
      await see(dialog, 'edit')
      await expect.poll(() => seen(dialog, 'edit')).toContain(n)
    }
    expect(await topOf(dialog, 'edit')).toBe(first)

    // From the other side.
    await scrollTo(dialog, 'edit', n + 14, 2)
    await see(dialog, 'read')
    await expect.poll(() => seen(dialog, 'read')).toContain(n + 14)
    for (let i = 0; i < 2; i++) {
      await page.getByTestId('prompt-bigger').click()
      await expect.poll(() => seen(page.locator('dialog'), 'read')).toContain(n + 14)
    }
  }
})

test('Escape three times: the list, then smaller, then closed (V32)', async ({ page }) => {
  const dialog = await start(page)
  await dialog.getByTestId('prompt-bigger').click()
  await expect(dialog.getByTestId('settings-heading')).toHaveText(FIRST)
  await dialog.getByTestId('prompt-copy-to').click()
  const list = dialog.getByTestId('prompt-copy-list')
  await expect(list).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(list).toBeHidden()
  await expect(dialog.getByTestId('settings-heading')).toHaveText(FIRST)
  await page.keyboard.press('Escape')
  await expect(dialog.getByTestId('settings-heading')).toHaveText('System prompt')
  await expect(dialog).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
  await expect(sidebarOf(page).getByTestId('settings')).toBeFocused()
})

test('what is not saved is there after a reload, and is saved as the file was (V33)', async ({ page }) => {
  let dialog = await start(page)
  await see(dialog, 'edit')
  await page.keyboard.press('Control+Home')
  await page.keyboard.type('typed\n')
  await expect(dialog.getByTestId('prompt-dirty')).toHaveCount(1)
  await page.reload()
  await expect(sidebarOf(page)).toBeVisible()
  dialog = await openSettings(page, 'systemPrompt')
  await expect(dialog.getByTestId('prompt-status')).toHaveText('Not saved yet')
  await expect(dialog.getByTestId('prompt-reader')).toContainText('typed')
  expect(readFileSync(FILES[0]!, 'utf8')).toBe(TEXT)
  await dialog.getByTestId('prompt-save').click()
  await expect(dialog.getByTestId('prompt-status')).toHaveText('Saved. New conversations use it. In an open one, type /reload.')
  expect(readFileSync(FILES[0]!, 'utf8')).toBe(`typed\r\n${TEXT}`)
  await expect(dialog.getByTestId('prompt-dirty')).toHaveCount(0)
})

test('320 px wide: all of it fits, also above a keyboard (V34)', async ({ page }) => {
  await page.addInitScript(() => {
    const viewport = Object.assign(new EventTarget(), {
      height: window.innerHeight,
      offsetTop: 0,
      scale: 1,
    })
    Object.defineProperty(window, 'visualViewport', { configurable: true, value: viewport })
  })
  const dialog = await start(page)
  await dialog.getByRole('tab', { name: LONG }).click()
  await see(dialog, 'edit')
  await page.keyboard.type('x')
  await page.setViewportSize({ width: 320, height: 640 })
  await page.evaluate(() => Object.assign(window.visualViewport!, { height: 640 }))

  const buttons = ['bigger', 'view-read', 'view-edit', 'undo', 'copy-to', 'save']
  async function fits() {
    for (const box of [dialog, dialog.getByTestId('settings-content'), page.locator('html')]) {
      const [all, shown] = await box.evaluate((el) => [el.scrollWidth, el.clientWidth])
      expect(all).toBeLessThanOrEqual(shown!)
    }
    for (const button of buttons) {
      await dialog.getByTestId(`prompt-${button}`).click({ trial: true })
    }
  }
  await fits()
  const tab = dialog.getByRole('tab', { name: LONG })
  const cut = await tab.locator('.truncate').evaluate((el) => el.scrollWidth > el.clientWidth)
  expect(cut).toBe(true)
  const [dot, whole] = [
    (await tab.getByTestId('prompt-dirty').boundingBox())!,
    (await tab.boundingBox())!,
  ]
  expect(dot.width).toBeGreaterThan(3)
  expect(dot.x + dot.width).toBeLessThanOrEqual(whole.x + whole.width)

  await page.evaluate(() => {
    Object.assign(window.visualViewport!, { height: 360 })
    window.visualViewport!.dispatchEvent(new Event('resize'))
  })
  for (const isBig of [false, true]) {
    if (isBig) await dialog.getByTestId('prompt-bigger').click()
    const save = (await dialog.getByTestId('prompt-save').boundingBox())!
    expect(save.y + save.height).toBeLessThanOrEqual(360)
    const text = (await dialog.getByTestId('prompt-editor').boundingBox())!
    expect(text.height).toBeGreaterThan(40)
    await fits()
  }

  await dialog.getByTestId('prompt-copy-to').click()
  const list = (await dialog.getByTestId('prompt-copy-list').boundingBox())!
  expect(list.y).toBeGreaterThanOrEqual(0)
  expect(list.x).toBeGreaterThanOrEqual(0)
  await dialog.getByTestId('prompt-copy-go').scrollIntoViewIfNeeded()
  await dialog.getByTestId('prompt-copy-cancel').click()
})

test('320 px wide: what a copy replaces and its button are seen at once (V34)', async ({ page }) => {
  // The core of these tests has folders for two agents only.
  const prompts = ['work', 'codex', 'notes', 'weichung'].map((name, i) => ({
    id: `P${i}`,
    name,
    path: `/none/${name}/CLAUDE.md`,
    linkTo: null,
    state: 'ok',
    error: null,
    size: null,
    mtime: null,
    content: `rules of ${name}`,
    hash: `h${i}`,
    maxBytes: null,
    instead: null,
    overrides: null,
    sharedWith: [],
  }))
  await page.route('**/api/agents/prompts', (route) => route.fulfill({ json: { prompts } }))
  await signIn(page)
  const dialog = await openSettings(page, 'systemPrompt')
  for (const name of ['codex', 'work']) {
    await dialog.getByRole('tab', { name }).click()
    await see(dialog, 'edit')
    await page.keyboard.type('x')
  }
  await page.setViewportSize({ width: 320, height: 640 })
  await dialog.getByTestId('prompt-copy-to').click()
  await dialog.getByTestId('prompt-copy-all').check()
  const list = dialog.getByTestId('prompt-copy-list')
  await expect(dialog.getByTestId('prompt-copy-go')).toHaveText('Save and copy to 3 agents')
  for (const seen of [
    dialog.getByTestId('prompt-copy-go'),
    dialog.getByTestId('prompt-copy-cancel'),
    list.getByText('Replaces the whole prompt of codex, notes, weichung.'),
    list.getByText('Unsaved text of codex will be replaced too.'),
  ]) {
    await expect(seen).toBeInViewport({ ratio: 1 })
  }
  expect(await list.evaluate((el) => el.scrollHeight - el.clientHeight)).toBe(0)
  const [box, content] = [
    (await list.boundingBox())!,
    (await dialog.getByTestId('settings-content').boundingBox())!,
  ]
  expect(box.y).toBeGreaterThanOrEqual(content.y)
  // The agents are what scrolls.
  await dialog.getByTestId('prompt-copy-target').last().getByRole('checkbox').uncheck()
  await expect(dialog.getByTestId('prompt-copy-go')).toHaveText('Save and copy to 2 agents')
})

async function letters(page: Page) {
  const dialog = page.getByRole('dialog', { name: 'Settings', exact: true })
  await see(dialog, 'edit')
  return dialog
    .getByTestId('prompt-editor')
    .locator('.cm-content')
    .evaluate((el) => getComputedStyle(el).fontSize)
}
async function onTouch(browser: Browser, check: (page: Page) => Promise<void>) {
  const context = await browser.newContext({
    baseURL: coreUrl,
    viewport: { width: 900, height: 420 },
    isMobile: true,
    hasTouch: true,
  })
  try {
    await check(await context.newPage())
  } finally {
    await context.close()
  }
}

test('the letters are large enough for iOS on touch, smaller with a mouse (V34)', async ({ page, browser }) => {
  await start(page)
  expect(await letters(page)).toBe('15px')
  await page.setViewportSize({ width: 600, height: 700 })
  await expect.poll(() => letters(page)).toBe('16px')
  await onTouch(browser, async (phone) => {
    await signIn(phone)
    await openSettings(phone, 'systemPrompt')
    expect(await letters(phone)).toBe('16px')
  })
})
