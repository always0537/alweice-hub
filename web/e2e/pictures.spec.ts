import type { Locator, Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  expect,
  freshLog,
  removeAgents,
  signIn,
  startConversation,
  test,
  work,
  writeScript,
} from './helpers'

// Pictures an agent showed (PRD-24), against the core's script driver (see helpers.ts) and copies
// stored through the core's test hook: what only a real browser and a real core show — the
// sandboxed frame drawing, its height, a picture that navigates, what a picture cannot reach, the
// built-in libraries, Enlarge, the new tab, the reading position, another browser and a phone.
// The card's states, texts and grouping are in tests/picture-card.test.ts and
// tests/turns-view.test.ts. Each test leaves without its agent and with the script empty (the
// copies stay; the core removes them after 30 days).
const AGENT = 'e2e pictures'
const S_PIC = '99999999-9999-4999-8999-999999999991'
const S_LIVE = '99999999-9999-4999-8999-999999999992'

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

/** Stores a copy of a picture with the core's test hook; answers its id. */
async function storePicture(page: Page, html: string, title = 'Flow'): Promise<string> {
  const res = await page.request.post('/api/test/pictures', {
    data: { session: 'e2e', path: 'C:\\d\\flow.html', title, html, createdAt: null },
  })
  expect(res.status(), await res.text()).toBe(200)
  return ((await res.json()) as { id: string }).id
}

/** A history item: the picture tool that showed `id`. */
const pictureItem = (id: string, n = 1, title = 'Flow') => ({
  type: 'tool',
  title,
  ok: true,
  toolCallId: `p${n}`,
  kind: 'picture',
  target: title,
  input: null,
  output: `Shown in the conversation as picture ${id}.`,
  diff: null,
  truncated: false,
  picture: { id, path: 'C:\\d\\flow.html', title },
})
const user = (text: string) => ({ type: 'user', text })
const assistant = (text: string, messageId = 'h1') => ({ type: 'assistant', text, messageId })
/** A long answer: `count` paragraphs, `Paragraph 1.` to `Paragraph <count>.`. */
const paragraphs = (count: number) =>
  Array.from({ length: count }, (_, i) => `Paragraph ${i + 1}.`).join('\n\n')

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

/** Writes a history of `items` and adds it; the conversation is then shown. */
async function showHistory(page: Page, items: unknown[], name: string) {
  const at = Math.floor(Date.now() / 1000) + 3600
  writeScript({
    log: freshLog(name),
    existing: [{ agentSessionId: S_PIC, title: 'Pictures', updatedAt: at }],
    history: { [S_PIC]: { items, title: 'Pictures', updatedAt: at } },
  })
  await addExisting(page, 'Pictures')
  await expect(page.getByTestId('resume')).toBeVisible()
}

const cards = (page: Page) => page.getByTestId('content').getByTestId('picture-card')
const frames = (page: Page) => page.getByTestId('content').getByTestId('picture-frame')
const scroller = (page: Page) => page.getByTestId('scroller')
const heightOf = async (l: Locator) => (await l.boundingBox())!.height
const widthOf = async (l: Locator) => (await l.boundingBox())!.width

/** Aborts every request that is not to the Hub. */
async function onlyTheHub(page: Page, origin: string) {
  await page.context().route(
    (url) => !url.href.startsWith(origin),
    (route) => route.abort(),
  )
}

const SIMPLE = '<body style="margin:0;background:#fff;color:#111"><div style="height:300px">Hi</div></body>'
const TALL = '<body style="margin:0;background:#fff;color:#111"><div style="height:2000px">Tall</div></body>'

test('a picture shows where the tool was called', async ({ page }) => {
  await page.setViewportSize({ width: 1200, height: 800 })
  await signedInWithAgent(page)
  const id = await storePicture(page, SIMPLE)
  const tall = await storePicture(page, TALL)
  await showHistory(page, [user('Draw it'), pictureItem(id, 1), assistant('More.'), pictureItem(tall, 2)], 'pictures-show')

  const card = cards(page).first()
  await expect(card.getByTestId('picture-title')).toHaveText('Flow')
  const frame = frames(page).first()
  await expect(frame).toBeVisible()
  await expect(frame).toHaveAttribute('sandbox', 'allow-scripts')
  await expect(frame).toHaveAttribute('referrerpolicy', 'no-referrer')
  await expect(frame).toHaveAttribute('src', new RegExp(`^/api/pictures/${id}/view\\?t=[A-Za-z0-9]{16,64}$`))
  await expect(page.frameLocator('[data-test=picture-frame] >> nth=0').getByText('Hi')).toBeVisible()
  // As wide as the conversation's column; as high as the picture.
  const column = page.getByTestId('content').getByTestId('items')
  expect(Math.abs((await widthOf(card)) - (await widthOf(column)))).toBeLessThanOrEqual(1)
  await expect.poll(() => heightOf(frame)).toBeGreaterThanOrEqual(296)
  expect(Math.abs((await heightOf(frame)) - 300)).toBeLessThanOrEqual(4)
  await expect(card.getByRole('button', { name: 'Enlarge' })).toBeVisible()
  await expect(card.getByRole('link', { name: 'Open in new tab' })).toBeVisible()

  // A picture higher than 80% of the scrolling area stops there and scrolls inside.
  const tallFrame = frames(page).nth(1)
  await tallFrame.scrollIntoViewIfNeeded()
  await expect(tallFrame).toBeVisible()
  const area = await scroller(page).evaluate((el) => el.clientHeight)
  await expect.poll(() => heightOf(tallFrame)).toBeGreaterThan(area * 0.8 - 3)
  expect(Math.abs((await heightOf(tallFrame)) - area * 0.8)).toBeLessThanOrEqual(2)
  const inside = page.frameLocator('[data-test=picture-frame] >> nth=1')
  await expect(inside.getByText('Tall')).toBeVisible()
  const scrolled = await inside.locator('body').evaluate(() => {
    window.scrollTo(0, 500)
    return window.scrollY
  })
  expect(scrolled).toBe(500)

  // Live: the placeholder (fixed height, no text) until the picture is ready, then the picture.
  writeScript({
    log: freshLog('pictures-live'),
    live: {
      start: { agentSessionId: S_LIVE },
      prompts: [
        {
          steps: [
            {
              type: 'tool_call',
              data: {
                toolCallId: 'p1',
                title: 'Flow',
                kind: 'picture',
                target: 'Flow',
                picture: { path: 'C:\\d\\flow.html', title: 'Flow' },
              },
            },
            {
              type: 'tool_result',
              data: {
                toolCallId: 'p1',
                ok: true,
                output: `Shown in the conversation as picture ${id}.`,
                picture: { id },
              },
            },
            { type: 'turn_ended', data: { reason: 'done' } },
          ],
        },
      ],
    },
  })
  // The picture's page answers late, so the placeholder can be seen.
  let release!: () => void
  const held = new Promise<void>((resolve) => (release = resolve))
  await page.route('**/api/pictures/*/view?t=*', async (route) => {
    await held
    await route.continue()
  })
  await startConversation(page, work, 'Draw it live')
  const placeholder = cards(page).first().getByTestId('picture-placeholder')
  await expect(placeholder).toBeVisible()
  await expect(placeholder).toHaveText('')
  expect(await heightOf(placeholder)).toBe(160)
  await expect(frames(page).first()).toBeHidden()
  release()
  await expect(frames(page).first()).toBeVisible()
  await expect(placeholder).toHaveCount(0)
  await expect(page.frameLocator('[data-test=picture-frame] >> nth=0').getByText('Hi')).toBeVisible()
})

test('a picture that navigates is put away', async ({ page, baseURL }) => {
  await onlyTheHub(page, new URL(baseURL!).origin)
  await signedInWithAgent(page)
  const pages = [
    "<head><script>location.href='about:blank'</script></head><body>One</body>",
    '<head><meta http-equiv="refresh" content="0;url=about:blank"></head><body>Two</body>',
    "<body>Three<script>addEventListener('load',()=>setTimeout(()=>location.href='about:blank',300))</script></body>",
  ]
  const ids: string[] = []
  for (const html of pages) ids.push(await storePicture(page, html))
  await showHistory(
    page,
    [user('Draw them'), pictureItem(ids[0], 1), assistant('Next.', 'h1'), pictureItem(ids[1], 2), assistant('Last.', 'h2'), pictureItem(ids[2], 3)],
    'pictures-navigate',
  )
  const unavailable = page.getByTestId('content').getByTestId('picture-unavailable')
  await expect(unavailable).toHaveCount(3)
  await expect(unavailable.first()).toHaveText('Picture unavailable')
  await expect(page.getByTestId('content').locator('iframe')).toHaveCount(0)
  await expect(cards(page).getByTestId('picture-enlarge')).toHaveCount(0)

  // Loaded again after a reload: navigating again, put away again.
  const loaded = ids.map((id) => page.waitForRequest((r) => r.url().includes(`/api/pictures/${id}/view?t=`)))
  await page.reload()
  await Promise.all(loaded)
  await expect(unavailable).toHaveCount(3)
  await expect(page.getByTestId('content').locator('iframe')).toHaveCount(0)
})

test('a picture cannot reach the Hub', async ({ page, baseURL }) => {
  const origin = new URL(baseURL!).origin
  const requests: string[] = []
  page.on('request', (r) => requests.push(r.url()))
  let popups = 0
  page.on('popup', () => (popups += 1))
  await onlyTheHub(page, origin)
  await signedInWithAgent(page)
  const html = `<body style="margin:0">
<pre id="out">waiting</pre>
<a href="https://example.com">Away</a>
<a href="https://example.com" target="_blank">Elsewhere</a>
<form id="f" action="/x"><input name="q" value="1"></form>
<script>
const r = {};
const attempt = (key, fn) => { try { r[key] = fn() ? 'ok' : 'blocked' } catch (e) { r[key] = 'blocked' } };
attempt('parent', () => parent.document.title !== undefined);
attempt('cookie', () => { document.cookie; return true });
attempt('top', () => { top.location = '/x'; return true });
attempt('open', () => window.open('/x') !== null);
attempt('rtc', () => { new RTCPeerConnection(); return true });
r.rtcType = typeof RTCPeerConnection;
const f = document.getElementById('f');
// A form the sandbox blocks never fires submit; one it lets through must still be stopped.
r.form = 'blocked';
f.addEventListener('submit', (e) => { r.form = e.defaultPrevented ? 'blocked' : 'ok' });
try { f.requestSubmit() } catch (e) { r.form = 'blocked' }
fetch('/api/sessions').then(() => 'ok', () => 'blocked').then((v) => {
  r.fetch = v;
  document.getElementById('out').textContent = JSON.stringify(r);
});
</script></body>`
  const id = await storePicture(page, html)
  await showHistory(page, [user('Try'), pictureItem(id)], 'pictures-sandbox')
  const hubUrl = page.url()

  const inside = page.frameLocator('[data-test=picture-frame]')
  await expect(inside.locator('#out')).not.toHaveText('waiting')
  const out = JSON.parse((await inside.locator('#out').textContent())!)
  expect(out).toEqual({
    parent: 'blocked',
    cookie: 'blocked',
    top: 'blocked',
    open: 'blocked',
    rtc: 'blocked',
    rtcType: 'undefined',
    form: 'blocked',
    fetch: 'blocked',
  })

  // Links go nowhere: the frame stays, the Hub stays where it is, no window opens.
  await inside.getByRole('link', { name: 'Away' }).click()
  await inside.getByRole('link', { name: 'Elsewhere' }).click()
  await page.waitForTimeout(500)
  await expect(frames(page)).toBeVisible()
  await expect(page.getByTestId('content').getByTestId('picture-unavailable')).toHaveCount(0)
  expect(page.url()).toBe(hubUrl)
  expect(popups).toBe(0)
  expect(requests.length).toBeGreaterThan(0)
  for (const url of requests) expect(url.startsWith(origin), url).toBe(true)
})

test('built-in libraries draw', async ({ page, baseURL }) => {
  const origin = new URL(baseURL!).origin
  const requests: string[] = []
  page.on('request', (r) => requests.push(r.url()))
  await onlyTheHub(page, origin)
  await signedInWithAgent(page)
  const mermaid = (graph: string) => `<body style="margin:0">
<script src="/picture-lib/mermaid@11/mermaid.min.js"></script>
<pre class="mermaid">${graph}</pre>
<script>mermaid.initialize({ startOnLoad: true })</script></body>`
  const chart = `<body style="margin:0"><div style="width:400px;height:200px"><canvas id="c"></canvas></div>
<script src="/picture-lib/chart.js@4/chart.umd.min.js"></script>
<script>new Chart(document.getElementById('c'), { type: 'bar', data: { labels: ['a', 'b'], datasets: [{ label: 'n', data: [1, 2] }] } })</script></body>`
  const ids = [
    await storePicture(page, mermaid('flowchart TD; A-->B'), 'Flow'),
    await storePicture(page, chart, 'Bars'),
    await storePicture(page, mermaid('flowchart TD; A--'), 'Broken'),
    await storePicture(page, "<body>Thrown<script>throw new Error('x')</script></body>", 'Thrown'),
  ]
  // The first read of a file after a build can take seconds on Windows, while the virus scanner
  // goes through it (over 2 s for Mermaid on an idle machine). Each library is read once here, so
  // the waits below are for the drawing only.
  for (const lib of ['mermaid@11/mermaid.min.js', 'chart.js@4/chart.umd.min.js']) {
    expect((await page.request.get(`/picture-lib/${lib}`)).status(), lib).toBe(200)
  }
  await showHistory(
    page,
    [
      user('Draw'),
      pictureItem(ids[0], 1, 'Flow'),
      assistant('Bars.', 'h1'),
      pictureItem(ids[1], 2, 'Bars'),
      assistant('Broken.', 'h2'),
      pictureItem(ids[2], 3, 'Broken'),
      assistant('Thrown.', 'h3'),
      pictureItem(ids[3], 4, 'Thrown'),
    ],
    'pictures-libs',
  )
  await expect(frames(page)).toHaveCount(4)
  const inside = (n: number) => page.frameLocator(`[data-test=picture-frame] >> nth=${n}`)
  await expect(inside(0).locator('svg').first()).toBeVisible()
  const canvas = inside(1).locator('canvas')
  await expect(canvas).toBeVisible()
  const size = await canvas.evaluate((c: HTMLCanvasElement) => [c.width, c.height])
  expect(size[0]).toBeGreaterThan(0)
  expect(size[1]).toBeGreaterThan(0)
  // A picture that fails is still shown as it is; the card is not a failed one.
  for (const n of [2, 3]) {
    await frames(page).nth(n).scrollIntoViewIfNeeded()
    await expect(frames(page).nth(n)).toBeVisible()
  }
  await expect(inside(3).getByText('Thrown')).toBeVisible()
  await expect(cards(page)).toHaveCount(4)
  await expect(page.getByTestId('content').locator('[data-test=tool][data-state=failed]')).toHaveCount(0)
  // The Hub goes on as before.
  await page.getByTestId('resume').scrollIntoViewIfNeeded()
  await expect(page.getByTestId('resume')).toBeEnabled()
  for (const url of requests) expect(url.startsWith(origin), url).toBe(true)
})

test('enlarge and close', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 700 })
  await signedInWithAgent(page)
  const id = await storePicture(page, SIMPLE)
  await showHistory(
    page,
    [user('Draw'), assistant(paragraphs(30), 'h1'), pictureItem(id), assistant(paragraphs(30), 'h2')],
    'pictures-enlarge',
  )
  const card = cards(page)
  await card.scrollIntoViewIfNeeded()
  await expect(frames(page)).toBeVisible()
  const top = await scroller(page).evaluate((el) => el.scrollTop)
  const enlarge = card.getByRole('button', { name: 'Enlarge' })
  const cardSrc = await frames(page).getAttribute('src')
  const enlarged = page.getByTestId('picture-enlarged')
  const bigFrame = enlarged.locator('iframe')
  const viewport = page.viewportSize()!

  // Escape on the Hub's page.
  await enlarge.click()
  await expect(enlarged).toBeVisible()
  const box = (await enlarged.boundingBox())!
  expect(box.x).toBe(0)
  expect(box.y).toBe(0)
  expect(box.width).toBe(viewport.width)
  expect(box.height).toBe(viewport.height)
  await expect(bigFrame).toBeVisible()
  const bigSrc = await bigFrame.getAttribute('src')
  expect(bigSrc).toMatch(new RegExp(`^/api/pictures/${id}/view\\?t=[A-Za-z0-9]{16,64}$`))
  expect(bigSrc).not.toBe(cardSrc)
  await expect(page.frameLocator('[data-test=picture-enlarged] iframe').getByText('Hi')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(enlarged).toHaveCount(0)
  await expect(enlarge).toBeFocused()
  expect(await scroller(page).evaluate((el) => el.scrollTop)).toBe(top)
  // The card's own frame was not loaded again.
  await expect(frames(page)).toBeVisible()
  expect(await frames(page).getAttribute('src')).toBe(cardSrc)

  // Escape inside the picture (I5).
  await enlarge.click()
  await expect(bigFrame).toBeVisible()
  await page.frameLocator('[data-test=picture-enlarged] iframe').locator('body').click()
  await page.keyboard.press('Escape')
  await expect(enlarged).toHaveCount(0)
  await expect(enlarge).toBeFocused()
  expect(await scroller(page).evaluate((el) => el.scrollTop)).toBe(top)

  // The close button.
  await enlarge.click()
  await expect(enlarged).toBeVisible()
  await enlarged.getByRole('button', { name: 'Close' }).click()
  await expect(enlarged).toHaveCount(0)
  await expect(enlarge).toBeFocused()
  expect(await scroller(page).evaluate((el) => el.scrollTop)).toBe(top)
  await expect(cards(page).getByTestId('picture-unavailable')).toHaveCount(0)
})

test('open in a new tab', async ({ page, context }) => {
  await signedInWithAgent(page)
  const id = await storePicture(page, SIMPLE)
  await showHistory(page, [user('Draw'), pictureItem(id)], 'pictures-tab')
  await expect(frames(page)).toBeVisible()
  const opened = context.waitForEvent('page')
  await cards(page).getByRole('link', { name: 'Open in new tab' }).click()
  const tab = await opened
  await tab.waitForLoadState()
  expect(new URL(tab.url()).pathname).toBe(`/api/pictures/${id}/view`)
  expect(new URL(tab.url()).search).toBe('')
  await expect(tab.getByText('Hi')).toBeVisible()
  const status = await tab.evaluate(() =>
    fetch('/api/sessions').then(
      (r) => r.status,
      () => 'blocked',
    ),
  )
  expect(status).not.toBe(200)
  await tab.close()
})

test('pictures keep the reading position', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 700 })
  await signedInWithAgent(page)
  // Grows by 400px when the test says so, well after it was ready.
  const growing = `<body style="margin:0;background:#fff"><div style="height:200px">Grows</div>
<script>addEventListener('message', (e) => { if (e.data === 'grow') { const d = document.createElement('div'); d.style.height = '400px'; document.body.appendChild(d) } })</script></body>`
  const grow = (frame: Locator) =>
    frame.evaluate((f: HTMLIFrameElement) => f.contentWindow!.postMessage('grow', '*'))
  const fromBottom = () =>
    scroller(page).evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight)
  const jump = page.getByTestId('jump-latest')

  // (a) At the bottom, the picture last: still at the bottom once it grew.
  const a = await storePicture(page, growing)
  await showHistory(page, [user('Draw'), assistant(paragraphs(40)), pictureItem(a)], 'pictures-scroll-a')
  await expect(frames(page)).toBeVisible()
  await expect.poll(fromBottom).toBeLessThan(2)
  const before = await heightOf(frames(page))
  await grow(frames(page))
  await expect.poll(() => heightOf(frames(page))).toBeGreaterThan(before + 100)
  await expect.poll(fromBottom).toBeLessThan(2)
  await expect(jump).toHaveCount(0)

  // (b) Scrolled up, the picture below what is seen: the scroll position does not move.
  writeScript({})
  const b = await storePicture(page, growing)
  const S_B = '99999999-9999-4999-8999-999999999993'
  const at = Math.floor(Date.now() / 1000) + 7200
  writeScript({
    log: freshLog('pictures-scroll-b'),
    existing: [{ agentSessionId: S_B, title: 'Below', updatedAt: at }],
    history: { [S_B]: { items: [user('Draw'), assistant(paragraphs(40)), pictureItem(b), assistant('After.', 'h2')], title: 'Below', updatedAt: at } },
  })
  await addExisting(page, 'Below')
  await expect(page.getByTestId('resume')).toBeVisible()
  await expect(frames(page)).toBeVisible()
  await scroller(page).evaluate((el) => (el.scrollTop = 100))
  await expect(jump).toBeVisible()
  const pictureTop = await frames(page).evaluate((f) => f.getBoundingClientRect().top)
  const areaBottom = await scroller(page).evaluate((el) => el.getBoundingClientRect().bottom)
  expect(pictureTop).toBeGreaterThan(areaBottom)
  const beforeB = await heightOf(frames(page))
  await grow(frames(page))
  await expect.poll(() => heightOf(frames(page))).toBeGreaterThan(beforeB + 100)
  expect(await scroller(page).evaluate((el) => el.scrollTop)).toBe(100)

  // (c) Scrolled down past the picture: what is read does not move.
  const c = await storePicture(page, growing)
  const S_C = '99999999-9999-4999-8999-999999999994'
  writeScript({
    log: freshLog('pictures-scroll-c'),
    existing: [{ agentSessionId: S_C, title: 'Above', updatedAt: at + 60 }],
    history: { [S_C]: { items: [user('Draw'), pictureItem(c), assistant(paragraphs(60))], title: 'Above', updatedAt: at + 60 } },
  })
  await addExisting(page, 'Above')
  await expect(page.getByTestId('resume')).toBeVisible()
  const reference = page.getByTestId('content').getByText('Paragraph 30.', { exact: true })
  await reference.scrollIntoViewIfNeeded()
  await expect(frames(page)).toBeAttached()
  // The picture ready (its frame shown), above what is seen.
  await expect.poll(() => frames(page).evaluate((f) => getComputedStyle(f).visibility)).toBe('visible')
  await reference.evaluate((el) => el.scrollIntoView({ block: 'center' }))
  await expect(jump).toBeVisible()
  const frameBottom = await frames(page).evaluate((f) => f.getBoundingClientRect().bottom)
  const areaTop = await scroller(page).evaluate((el) => el.getBoundingClientRect().top)
  expect(frameBottom).toBeLessThan(areaTop)
  const refTop = await reference.evaluate((el) => el.getBoundingClientRect().top)
  const beforeC = await frames(page).evaluate((f) => f.getBoundingClientRect().height)
  await grow(frames(page))
  await expect
    .poll(() => frames(page).evaluate((f) => f.getBoundingClientRect().height))
    .toBeGreaterThan(beforeC + 100)
  await page.waitForTimeout(100)
  const refAfter = await reference.evaluate((el) => el.getBoundingClientRect().top)
  expect(Math.abs(refAfter - refTop)).toBeLessThanOrEqual(2)
})

test('another browser sees the same pictures', async ({ page, browser, baseURL }) => {
  await signedInWithAgent(page)
  const id = await storePicture(page, SIMPLE)
  await showHistory(page, [user('Draw'), pictureItem(id)], 'pictures-other')
  await expect(frames(page)).toBeVisible()
  const url = page.url()

  const other = await browser.newContext({ baseURL })
  try {
    const second = await other.newPage()
    await signIn(second)
    await second.goto(url)
    for (let round = 0; round < 2; round++) {
      await expect(cards(second).getByTestId('picture-title')).toHaveText('Flow')
      await expect(frames(second)).toBeVisible()
      await expect(frames(second)).toHaveAttribute('src', new RegExp(`^/api/pictures/${id}/view\\?t=`))
      await expect(second.frameLocator('[data-test=picture-frame]').getByText('Hi')).toBeVisible()
      if (round === 0) await second.reload()
    }
  } finally {
    await other.close()
  }
})

test('pictures on a phone', async ({ page }) => {
  await signedInWithAgent(page)
  const id = await storePicture(page, SIMPLE)
  await showHistory(page, [user('Draw'), pictureItem(id)], 'pictures-phone')
  await page.setViewportSize({ width: 360, height: 740 })
  await expect(frames(page)).toBeVisible()
  const sideways = await page.evaluate(() => {
    const el = document.scrollingElement!
    return el.scrollWidth - el.clientWidth
  })
  expect(sideways).toBeLessThanOrEqual(0)
  const card = cards(page)
  const column = page.getByTestId('content').getByTestId('items')
  expect(Math.abs((await widthOf(card)) - (await widthOf(column)))).toBeLessThanOrEqual(1)
  for (const target of [card.getByRole('button', { name: 'Enlarge' }), card.getByRole('link', { name: 'Open in new tab' })]) {
    const box = (await target.boundingBox())!
    expect(box.width).toBeGreaterThanOrEqual(44)
    expect(box.height).toBeGreaterThanOrEqual(44)
  }
  await card.getByRole('button', { name: 'Enlarge' }).click()
  const close = page.getByTestId('picture-enlarged').getByRole('button', { name: 'Close' })
  await expect(close).toBeVisible()
  await expect(close).toBeInViewport({ ratio: 1 })
  const box = (await close.boundingBox())!
  expect(box.width).toBeGreaterThanOrEqual(44)
  expect(box.height).toBeGreaterThanOrEqual(44)
  await close.click()
  await expect(page.getByTestId('picture-enlarged')).toHaveCount(0)
})
