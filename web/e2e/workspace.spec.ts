import { expect, type Browser, type BrowserContext, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  coreUrl,
  removeAgents,
  sidebarOf,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

// The three areas and the tabs (PRD-37) in a real browser against a real core: the columns'
// actual widths, the tabs restored on loading the page again, a file's address opened in another
// browser, the tab bar scrolling sideways, and the narrow-screen files drawer covering the main
// area. Each test leaves without its agent and with the script empty.
const AGENT = 'e2e workspace'

const S_ONE = 'f1f1f1f1-f1f1-4f1f-8f1f-f1f1f1f1f1f1'
const S_TWO = 'f2f2f2f2-f2f2-4f2f-8f2f-f2f2f2f2f2f2'
const later = Math.floor(Date.now() / 1000) + 3600

const user = (t: string) => ({ type: 'user', text: t })
const assistant = (t: string, messageId: string) => ({ type: 'assistant', text: t, messageId })

const contexts: BrowserContext[] = []

test.afterEach(async () => {
  writeScript({})
  for (const c of contexts.splice(0)) await c.close()
  await removeAgents((name) => name === AGENT)
})

/** A new signed-in browser, closed after the test. */
async function otherBrowser(browser: Browser) {
  const context = await browser.newContext()
  contexts.push(context)
  const page = await context.newPage()
  await signIn(page)
  return page
}

/** The code a file's address holds for `path` on this machine, as the core gives it. */
async function codeOf(page: Page, path: string): Promise<string> {
  const res = await page.request.post('/api/files/link', {
    data: { machine: 'local', path },
    headers: { Origin: coreUrl, 'Content-Type': 'application/json' },
  })
  expect(res.ok(), `${res.status()} ${await res.text()}`).toBe(true)
  return ((await res.json()) as { code: string }).code
}

const tabBarOf = (page: Page) => page.getByTestId('tab-bar')
const tabsOf = (page: Page) => tabBarOf(page).getByTestId('tab')
const currentTabOf = (page: Page) => tabBarOf(page).locator('[data-test=tab][aria-current=page]')
const contentOf = (page: Page) => page.getByTestId('content')
const panelOf = (page: Page) => page.getByTestId('right-panel')

async function widthOf(page: Page, testId: string): Promise<number> {
  const box = await page.getByTestId(testId).boundingBox()
  if (!box) throw new Error(`${testId} has no box`)
  return box.width
}

test('three areas, tabs kept and file addresses', async ({ page, browser }) => {
  test.setTimeout(120_000)
  writeScript({
    log: '',
    existing: [
      { agentSessionId: S_ONE, title: 'Tab one', updatedAt: later },
      { agentSessionId: S_TWO, title: 'Tab two', updatedAt: later - 60 },
    ],
    history: {
      [S_ONE]: { items: [user('one'), assistant('First.', 'm1')], title: 'Tab one', updatedAt: later },
      [S_TWO]: {
        items: [user('two'), assistant('Second.', 'm2')],
        title: 'Tab two',
        updatedAt: later - 60,
      },
    },
  })
  await page.setViewportSize({ width: 1280, height: 800 })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)

  // 1. Two conversations, each a tab; the one added last is current.
  await addExisting(page, 'Tab one')
  await addExisting(page, 'Tab two')
  await expect(tabsOf(page)).toHaveCount(2)
  await expect(tabsOf(page).nth(1)).toHaveAttribute('aria-current', 'page')
  await expect(tabsOf(page).nth(1)).toContainText('Tab two')

  // 2. The files panel opens as a third column; the main area stays at least 480px wide.
  await page.getByTestId('files-button').click()
  await expect(panelOf(page)).toBeVisible()
  await expect(sidebarOf(page)).toBeVisible()
  expect(await widthOf(page, 'content')).toBeGreaterThanOrEqual(480)

  // 3. A file's address: its tab opens, and the address has no file name in it.
  const notes = await codeOf(page, `${work}/notes.md`)
  await page.goto(`/files/${notes}`)
  await expect(tabsOf(page)).toHaveCount(3)
  await expect(currentTabOf(page)).toContainText('notes.md')
  expect(page.url()).not.toContain('notes')

  // 4. Loading the page again restores the tabs, their order, the current one and the panel.
  await page.reload()
  await expect(tabsOf(page)).toHaveCount(3)
  await expect(tabsOf(page)).toContainText(['Tab one', 'Tab two', 'notes.md'])
  await expect(currentTabOf(page)).toContainText('notes.md')
  await expect(panelOf(page)).toBeVisible()

  // 5. The same address in another browser shows the same file.
  const other = await otherBrowser(browser)
  await other.goto(`/files/${notes}`)
  await expect(currentTabOf(other)).toContainText('notes.md')

  // 6. A narrower window closes the files panel first.
  await page.bringToFront()
  await page.setViewportSize({ width: 1000, height: 800 })
  await expect(panelOf(page)).toHaveCount(0)
  await expect(sidebarOf(page)).toBeVisible()
  expect(await widthOf(page, 'content')).toBeGreaterThanOrEqual(480)

  // 7. More tabs than fit: the tab bar scrolls sideways, with the current tab in view.
  await page.setViewportSize({ width: 1280, height: 800 })
  for (let i = 1; i <= 12; i++) {
    const name = `f${String(i).padStart(2, '0')}.md`
    await page.goto(`/files/${await codeOf(page, `${work}/${name}`)}`)
    await expect(currentTabOf(page)).toContainText(name)
  }
  const strip = page.getByTestId('tab-strip')
  expect(await strip.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true)
  const stripBox = (await strip.boundingBox())!
  const currentBox = (await currentTabOf(page).boundingBox())!
  expect(currentBox.x).toBeGreaterThanOrEqual(stripBox.x - 1)
  expect(currentBox.x + currentBox.width).toBeLessThanOrEqual(stripBox.x + stripBox.width + 1)
  expect(
    await strip.evaluate((el) => {
      el.scrollLeft = 0
      return el.scrollLeft
    }),
  ).toBe(0)
  expect(
    await strip.evaluate((el) => {
      el.scrollLeft = el.scrollWidth
      return el.scrollLeft
    }),
  ).toBeGreaterThan(0)
  // The mouse wheel scrolls it too, up to the left and down to the right.
  const scrolled = () => strip.evaluate((el) => el.scrollLeft)
  const atEnd = await scrolled()
  await strip.hover()
  await page.mouse.wheel(0, -100)
  await expect.poll(scrolled).toBeLessThan(atEnd)
  const left = await scrolled()
  await page.mouse.wheel(0, 50)
  await expect.poll(scrolled).toBeGreaterThan(left)

  // 8. On a narrow screen the files drawer covers the main area until it is closed.
  await page.setViewportSize({ width: 375, height: 700 })
  await page.getByTestId('narrow-files').click()
  await expect(panelOf(page)).toBeVisible()
  const hit = () =>
    page.evaluate(() => {
      const content = document.querySelector('[data-test=content]')!
      const box = content.getBoundingClientRect()
      const el = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2)
      return {
        panel: el?.closest('[data-test=right-panel]') !== null,
        content: el !== null && content.contains(el),
      }
    })
  await expect.poll(hit).toEqual({ panel: true, content: false })
  await page.getByTestId('right-close').click()
  await expect(panelOf(page)).toHaveCount(0)
  await expect.poll(hit).toEqual({ panel: false, content: true })
  await expect(contentOf(page)).toBeVisible()
})
