import { rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Locator, Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  coreUrl,
  expect,
  freshLog,
  removeAgents,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

// The content of the main area as its width changes, with real lines that wrap (PRD-42): what is
// being read stays where it is, and the room left at the sides goes by the content's own width.
const AGENT = 'e2e width'
const SESSION = 'eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee'
const updatedAt = Math.floor(Date.now() / 1000) + 3600
/** Long enough to take more lines the narrower it gets, each a little longer than the last. */
const words = (n: number) => `Part ${n} ${'of a long text that wraps '.repeat(12 + (n % 9))}`

const WIDE = { width: 1280, height: 720 }
const NARROWER = { width: 900, height: 720 }

const FILES = {
  // Too large to edit: the viewer reads it.
  big: join(work, 'part-content-big.txt'),
  text: join(work, 'part-content.txt'),
  markdown: join(work, 'part-content.md'),
}

test.afterEach(async () => {
  for (const path of Object.values(FILES)) rmSync(path, { force: true })
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

/** What is at the top of what `scroller` shows, of its elements `selector`, and how far down. */
const atTop = (scroller: Locator, selector: string) =>
  scroller.evaluate((el, selector) => {
    const top = el.getBoundingClientRect().top
    const found = [...el.querySelectorAll(selector)].findIndex(
      (x) => x.getBoundingClientRect().bottom > top + 1,
    )
    const shown = el.querySelectorAll(selector)[found]!
    return { text: shown.textContent!.trim().slice(0, 12), top: shown.getBoundingClientRect().top - top }
  }, selector)

/**
 * Until what follows from the last change is drawn. Nothing on the page says so, and trying again
 * until the place is right could pass before the new width is there.
 */
const settled = (page: Page) =>
  page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        let left = 10
        const next = () => (left-- > 0 ? requestAnimationFrame(next) : resolve())
        next()
      }),
  )

/** Adds a conversation of these items, titled `title`, and shows it at `WIDE`. */
async function openConversation(page: Page, title: string, items: Record<string, unknown>[]) {
  writeScript({
    log: freshLog('part-content'),
    existing: [{ agentSessionId: SESSION, title, updatedAt }],
    history: { [SESSION]: { items, title, updatedAt } },
  })
  await page.setViewportSize(WIDE)
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addExisting(page, title)
}

/** Scrolls to the middle and changes the width there and back: the top stays the same. */
async function staysThroughWidths(page: Page, scroller: Locator, selector: string) {
  await scroller.evaluate((el) => {
    el.scrollTop = Math.min(el.scrollHeight, 40_000) / 2
  })
  await settled(page)
  const before = await atTop(scroller, selector)
  const scrolled = [await scroller.evaluate((el) => el.scrollTop)]
  for (const size of [NARROWER, WIDE]) {
    await page.setViewportSize(size)
    await settled(page)
    const now = await atTop(scroller, selector)
    expect(now.text).toBe(before.text)
    expect(Math.abs(now.top - before.top)).toBeLessThan(2)
    scrolled.push(await scroller.evaluate((el) => el.scrollTop))
  }
  // What is above took more room, or it would have stayed by itself.
  expect(scrolled[1]).not.toBe(scrolled[0])
}

async function openFile(page: Page, path: string) {
  const res = await page.request.post('/api/files/link', {
    data: { machine: 'local', path },
    headers: { Origin: coreUrl, 'Content-Type': 'application/json' },
  })
  expect(res.ok(), `${res.status()} ${await res.text()}`).toBe(true)
  const { code } = (await res.json()) as { code: string }
  await page.goto(`/files/${code}`)
}

test('a conversation keeps its place as the window gets narrower, and its sides fit', async ({ page }) => {
  const items = Array.from({ length: 40 }, (_, n) => [
    { type: 'user', text: `question ${n}` },
    { type: 'assistant', text: words(n), messageId: `m${n}` },
  ]).flat()
  await openConversation(page, 'Wide and narrow', items)
  await expect(page.getByTestId('content').getByText('question 39', { exact: true })).toBeVisible()
  const body = page.getByTestId('conversation-body')
  await expect(body).toHaveCSS('padding-left', '24px')
  await expect(body).toHaveCSS('padding-right', '24px')

  await staysThroughWidths(page, page.getByTestId('scroller'), '[data-turn-key]')

  // By its own width, not the window's: with the sidebar beside it, it is narrow already.
  await page.setViewportSize(NARROWER)
  await expect(body).toHaveCSS('padding-left', '14px')
  await page.setViewportSize({ width: 375, height: 720 })
  await expect(body).toHaveCSS('padding-left', '14px')
  await expect(body).toHaveCSS('padding-right', '14px')
})

test('a long answer keeps the paragraph being read at the top', async ({ page }) => {
  const paragraphs = Array.from({ length: 60 }, (_, n) => words(n))
  await openConversation(page, 'Long answer', [
    { type: 'user', text: 'question' },
    { type: 'assistant', text: paragraphs.join('\n\n'), messageId: 'm1' },
  ])
  await expect(page.getByTestId('content').getByText('Part 59')).toBeVisible()
  await staysThroughWidths(page, page.getByTestId('scroller'), '.md p')
})

test('a paragraph taller than the screen keeps the line being read at the top', async ({ page }) => {
  const text = Array.from({ length: 1500 }, (_, n) => `word${n}`).join(' ')
  await openConversation(page, 'Long paragraph', [
    { type: 'user', text: 'question' },
    { type: 'assistant', text, messageId: 'm1' },
  ])
  const scroller = page.getByTestId('scroller')
  await expect(scroller.getByText('word1499')).toBeVisible()
  /** How far down the word `n` is; without `n`, the number of the one at the top. */
  const word = (n?: number) =>
    scroller.evaluate((el, n) => {
      const text = el.querySelector('.md p')!.firstChild!
      const top = el.getBoundingClientRect().top
      const topOf = (n: number) => {
        const at = text.textContent!.indexOf(`word${n}`)
        const range = document.createRange()
        range.setStart(text, at)
        range.setEnd(text, at + 1)
        return range.getBoundingClientRect().top - top
      }
      if (n !== undefined) return topOf(n)
      let first = 0
      while (topOf(first) < 0) first++
      return first
    }, n)

  await scroller.evaluate((el) => {
    el.scrollTop = el.scrollHeight / 2
  })
  await settled(page)
  const read = await word()
  const before = await word(read)
  const line = 24
  for (const size of [NARROWER, WIDE]) {
    await page.setViewportSize(size)
    await settled(page)
    expect(Math.abs((await word(read)) - before)).toBeLessThanOrEqual(line)
  }
})

test('files keep their place as the window gets narrower', async ({ page }) => {
  const lines = Array.from({ length: 400 }, (_, n) => words(n))
  writeFileSync(FILES.text, `${lines.join('\n')}\n`)
  writeFileSync(FILES.markdown, `${lines.join('\n\n')}\n`)
  writeFileSync(FILES.big, `${lines.join('\n')}\n`.repeat(90))
  await page.setViewportSize(WIDE)
  await signIn(page)

  await openFile(page, FILES.text)
  await page.getByTestId('wrap-lines').click()
  await expect(page.locator('.cm-lineWrapping')).toBeVisible()
  await staysThroughWidths(page, page.locator('.cm-scroller'), '.cm-line')

  await openFile(page, FILES.big)
  await expect(page.getByTestId('text-line').first()).toBeVisible()
  await staysThroughWidths(page, page.getByTestId('text-scroll'), '[data-test=text-code]')

  await openFile(page, FILES.markdown)
  await expect(page.getByTestId('markdown-body')).toBeVisible()
  await staysThroughWidths(page, page.getByTestId('markdown-scroll'), 'p')
})
