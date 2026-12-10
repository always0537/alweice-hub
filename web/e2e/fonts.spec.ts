import { mkdirSync, readdirSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { expect, test, type Locator, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  openAgentSettings,
  openDetails,
  openNewConversation,
  removeAgentsVia,
  rowsOf,
  sidebarOf,
  signIn,
  home,
  unfold,
  work,
  writeScript,
} from './helpers'

// The fonts the web app draws with, read through the Chrome DevTools Protocol
// (CSS.getPlatformFontsForNode): Chinese in the system font (Microsoft JhengHei on Windows, the
// system's pick elsewhere), code in the bundled JetBrains Mono, other English in IBM Plex Sans,
// and neither Noto Sans TC nor IBM Plex Mono downloaded or built. The interface texts are all
// English, so Chinese comes in through the data: conversation titles, folders, agent names,
// requests, answers and tool calls. Each test leaves without its agents and folders, with the
// script empty.
const AGENT = '字型代理'
const SPARE = '字型備用'
// A working folder inside the shared one, and a config folder for the agent that is not signed in.
const cnFolder = join(work, '中文資料夾')
const cnConfig = join(home, '中文設定')

const S_A = '99999999-9999-4999-8999-999999999991'
const S_B = '99999999-9999-4999-8999-999999999992'

const at = 1765000000
const history = (title: string) => ({
  items: [{ type: 'user', text: title }],
  title,
  updatedAt: at,
})
const existing = (...titles: [string, string][]) => ({
  existing: titles.map(([agentSessionId, title]) => ({ agentSessionId, title, updatedAt: at })),
  history: Object.fromEntries(titles.map(([id, title]) => [id, history(title)])),
})

const done = { type: 'turn_ended', data: { reason: 'done' } }
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const noChange = { output: null, diff: null, title: null, kind: null, target: null, truncated: false }
const permission = {
  type: 'request',
  data: {
    requestId: 'r1',
    kind: 'permission',
    title: '修改設定',
    body: null,
    options: [
      { id: 'allow', label: '允許一次' },
      { id: 'deny', label: '拒絕' },
    ],
  },
}

const CODE = 'const f = (a) => a -> b != c >= d // 中文註解'
const OUTPUT = '輸出 a->b != c'
const codeBlock = ['```js', CODE, '```'].join('\n')
const markdown = [
  '# 中文標題',
  '',
  '一般段落的中文',
  '',
  '**粗體中文**',
  '',
  '| 欄位 | 說明 |',
  '|---|---|',
  '| 甲 | 乙 |',
  '',
  '`const 名稱 = 1`',
  '',
  codeBlock,
  '',
  'Plain English words.',
].join('\n')
const toolSteps = [
  {
    type: 'tool_call',
    data: {
      toolCallId: 't1',
      title: 'Edit 中文.rs',
      kind: 'edit',
      target: '中文.rs',
      input: null,
      diff: { path: '中文.rs', oldText: '舊\n', newText: '新\n' },
      truncated: false,
    },
  },
  { type: 'tool_result', data: { toolCallId: 't1', ok: true, ...noChange } },
  {
    type: 'tool_call',
    data: {
      toolCallId: 't2',
      title: 'Run cat 中文.txt',
      kind: 'execute',
      target: 'cat 中文.txt',
      input: null,
      diff: null,
      truncated: false,
    },
  },
  { type: 'tool_result', data: { toolCallId: 't2', ok: true, ...noChange, output: OUTPUT } },
]

type PlatformFont = { familyName: string; postScriptName: string; isCustomFont: boolean; glyphCount: number }

/** The fonts Chromium drew `target`'s text with, including every element inside it. */
async function fontsOf(target: Locator): Promise<PlatformFont[]> {
  const page = target.page()
  await expect(target).toBeVisible()
  await page.evaluate(() => document.fonts.ready.then(() => undefined))
  await target.evaluate((el) => el.setAttribute('data-font-probe', ''))
  const cdp = await page.context().newCDPSession(page)
  try {
    await cdp.send('DOM.enable')
    await cdp.send('CSS.enable')
    const { root } = await cdp.send('DOM.getDocument', { depth: 0 })
    const { nodeId } = await cdp.send('DOM.querySelector', { nodeId: root.nodeId, selector: '[data-font-probe]' })
    const { nodeIds } = await cdp.send('DOM.querySelectorAll', { nodeId, selector: '*' })
    const fonts: PlatformFont[] = []
    for (const id of [nodeId, ...nodeIds]) {
      fonts.push(...(await cdp.send('CSS.getPlatformFontsForNode', { nodeId: id })).fonts)
    }
    return fonts
  } finally {
    await cdp.detach()
    await target.evaluate((el) => el.removeAttribute('data-font-probe'))
  }
}

/** On Windows, whether Chromium draws Chinese with Microsoft JhengHei on this machine. */
async function hasJhengHei(page: Page): Promise<boolean> {
  await page.evaluate(() => {
    const probe = document.createElement('span')
    probe.id = 'jhenghei-probe'
    probe.textContent = '中文探針' // Chinese only, weight 400 (inherits body's --font-sans)
    document.body.append(probe)
  })
  const probe = page.locator('#jhenghei-probe')
  const fonts = await fontsOf(probe)
  await probe.evaluate((el) => el.remove())
  return fonts.length > 0 && fonts.every((f) => f.postScriptName.startsWith('MicrosoftJhengHei'))
}

const NO_JHENGHEI = 'Microsoft JhengHei is not installed on this machine; the Windows-only font checks were not run'

/** Whether to run the Windows-only checks; records why not when on Windows without JhengHei. */
async function windowsFontChecks(page: Page): Promise<boolean> {
  if (process.platform !== 'win32') return false
  if (await hasJhengHei(page)) return true
  test.info().annotations.push({ type: 'windows-font-checks', description: NO_JHENGHEI })
  console.log(NO_JHENGHEI)
  return false
}

const names = (fonts: PlatformFont[]) => fonts.map((f) => f.postScriptName)

/** Only Chinese: drawn with system fonts only; with JhengHei's `face` where its checks run. */
async function expectChinese(target: Locator, face: 'Regular' | 'Bold', jhengHei: boolean) {
  const fonts = await fontsOf(target)
  expect(fonts.length).toBeGreaterThan(0)
  expect(fonts.filter((f) => f.isCustomFont), 'no bundled font').toEqual([])
  if (jhengHei) {
    expect(names(fonts).filter((n) => n !== `MicrosoftJhengHei${face}`), `only JhengHei ${face}`).toEqual([])
  }
}

/**
 * In the code font: English in JetBrains Mono; Chinese, when there is some, in a system font
 * (JhengHei Regular where its checks run), and otherwise nothing in a system font.
 */
async function expectCode(target: Locator, { chinese }: { chinese: boolean }, jhengHei: boolean) {
  const fonts = await fontsOf(target)
  const custom = fonts.filter((f) => f.isCustomFont)
  const system = fonts.filter((f) => !f.isCustomFont)
  expect(custom.length, 'some text in a bundled font').toBeGreaterThan(0)
  expect(names(custom).filter((n) => !n.startsWith('JetBrainsMono-')), 'bundled font is JetBrains Mono').toEqual([])
  if (chinese) {
    expect(system.length, 'Chinese in a system font').toBeGreaterThan(0)
    if (jhengHei) {
      expect(names(system).filter((n) => n !== 'MicrosoftJhengHeiRegular'), 'only JhengHei Regular').toEqual([])
    }
  } else {
    expect(names(system), 'no system font').toEqual([])
  }
}

/** Only English, not code: all in IBM Plex Sans. */
async function expectPlexSans(target: Locator) {
  const fonts = await fontsOf(target)
  expect(fonts.length).toBeGreaterThan(0)
  expect(
    fonts.filter((f) => !f.isCustomFont || !f.postScriptName.startsWith('IBMPlexSans-')),
    'only IBM Plex Sans',
  ).toEqual([])
}

/** Records every URL the page asks for, from now on. */
function requestsOf(page: Page): string[] {
  const urls: string[] = []
  page.on('request', (r) => urls.push(r.url()))
  return urls
}

/** Neither Noto Sans TC nor IBM Plex Mono was downloaded, and JetBrains Mono was. */
function expectFontRequests(urls: string[]) {
  expect(urls.filter((u) => /noto-sans-tc|ibm-plex-mono/.test(u))).toEqual([])
  expect(urls.some((u) => u.includes('jetbrains-mono'))).toBe(true)
}

/** Presses Escape until `dialog` is closed (a first Escape may only close a menu inside it). */
async function escapeFrom(page: Page, dialog: Locator) {
  await expect(async () => {
    await page.keyboard.press('Escape')
    await expect(dialog).toBeHidden({ timeout: 500 })
  }).toPass()
}

const contentOf = (page: Page) => page.getByTestId('content')
const cardOf = (page: Page, title: string) => rowsOf(page).filter({ hasText: title })

/** Starts a conversation in the work folder and sends `first` from the composer. */
async function newSession(page: Page, first: string) {
  const dialog = await openNewConversation(page)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await page.getByTestId('chat-input').fill(first)
  await page.getByTestId('chat-input').press('Enter')
}

test.describe('in the browser', () => {
  test.beforeEach(() => {
    mkdirSync(cnFolder, { recursive: true })
    mkdirSync(cnConfig, { recursive: true })
  })

  test.afterEach(async ({ page }) => {
    writeScript({})
    await removeAgentsVia(page.request, (name) => name === AGENT || name === SPARE)
    rmSync(cnFolder, { recursive: true, force: true })
    rmSync(cnConfig, { recursive: true, force: true })
    await page.setViewportSize({ width: 1280, height: 720 })
  })

  test('Chinese in the sidebar, requests and dialogs uses the system font', async ({ page }) => {
    writeScript({
      ...existing([S_A, '甲對話'], [S_B, '乙對話']),
      live: {
        prompts: [{ steps: [permission] }],
        answers: [{ match: 'allow', steps: [done] }],
      },
    })
    const urls = requestsOf(page)
    await signIn(page)
    const jhengHei = await windowsFontChecks(page)
    await addAgent(page, '~/.claude-e2e', AGENT)
    await addAgent(page, cnConfig, SPARE)

    // 甲 waits for an answer; 乙, in the Chinese folder, is shown.
    await addExisting(page, '甲對話', work)
    await page.getByTestId('resume').click()
    await expect(page.getByTestId('chat-input')).toBeVisible()
    await page.getByTestId('chat-input').fill('go')
    await page.getByTestId('chat-input').press('Enter')
    await expect(contentOf(page).getByTestId('request')).toBeVisible()
    await addExisting(page, '乙對話', cnFolder)
    await expect(cardOf(page, '乙對話')).toHaveAttribute('aria-current', 'page')
    await expect(cardOf(page, '甲對話')).toHaveAttribute('data-status', 'waiting')

    // The sidebar. (乙 was just clicked, so its time is hidden; 甲's is not.)
    await expectChinese(cardOf(page, '乙對話').getByTestId('session-title'), 'Regular', jhengHei)
    await expectChinese(cardOf(page, '甲對話').getByTestId('session-title'), 'Regular', jhengHei)
    const cnToggle = sidebarOf(page).getByTestId('project-toggle').filter({ hasText: '中文資料夾' })
    await expectChinese(cnToggle.getByTestId('project-name'), 'Regular', jhengHei)
    await expectCode(cardOf(page, '甲對話').getByTestId('session-time'), { chinese: false }, jhengHei)
    await expectCode(sidebarOf(page).getByTestId('filter-count').first(), { chinese: false }, jhengHei)
    await cnToggle.click()
    await expectCode(cnToggle.locator('.font-mono'), { chinese: false }, jhengHei)
    await cnToggle.click()
    await expect(cardOf(page, '乙對話')).toBeVisible()

    // The narrow screen's title.
    await page.setViewportSize({ width: 760, height: 700 })
    await expectChinese(page.getByTestId('narrow-title'), 'Regular', jhengHei)
    await page.setViewportSize({ width: 1280, height: 720 })

    // The details of 乙.
    const details = await openDetails(page)
    await expectChinese(details.getByTestId('session-agent'), 'Regular', jhengHei)
    await expectCode(details.getByTestId('session-cwd'), { chinese: true }, jhengHei)
    await expectCode(details.getByTestId('session-id'), { chinese: false }, jhengHei)
    await page.keyboard.press('Escape')
    await expect(details).toBeHidden()

    // 甲's request, then its answered label.
    await cardOf(page, '甲對話').click()
    const card = contentOf(page).getByTestId('request')
    await expectChinese(card.getByTestId('request-title'), 'Bold', jhengHei)
    await expectChinese(card.getByTestId('request-option').first(), 'Regular', jhengHei)
    await card.getByRole('button', { name: '允許一次' }).click()
    await expect(card).toHaveCount(0)
    await unfold(page)
    await expectChinese(
      contentOf(page).getByTestId('answered-request').getByTestId('request-label'),
      'Regular',
      jhengHei,
    )

    // Agent settings.
    const settings = await openAgentSettings(page)
    const agents = settings.getByTestId('agent')
    await expectChinese(agents.filter({ hasText: AGENT }).getByTestId('name'), 'Regular', jhengHei)
    await expectCode(agents.filter({ hasText: SPARE }).getByTestId('folder'), { chinese: true }, jhengHei)
    const cli = settings.getByTestId('cli').first().locator('.font-mono')
    await expect(cli).toHaveCount(2)
    await expect(cli.nth(1)).toHaveText('9.9.9')
    await expectCode(cli.nth(0), { chinese: false }, jhengHei)
    await expectCode(cli.nth(1), { chinese: false }, jhengHei)
    const configFolder = settings.getByTestId('add-form').getByLabel('Config folder')
    await configFolder.fill('中文資料夾 abc')
    await expectCode(configFolder, { chinese: true }, jhengHei)
    await escapeFrom(page, settings)

    // New conversation: the agent menu and the working folder, which keeps what is typed.
    const dialog = await openNewConversation(page)
    await page.locator('#new-conversation-agent').click()
    await expectChinese(
      page.locator('#new-conversation-agent-list [role=option][aria-selected=true] span.block').first(),
      'Regular',
      jhengHei,
    )
    await page.keyboard.press('Escape')
    await expect(page.locator('#new-conversation-agent-list')).toBeHidden()
    await expect(dialog).toBeVisible()
    const folder = dialog.getByLabel('Working folder')
    await folder.fill('a->b')
    await expect(folder).toHaveValue('a->b')
    await folder.fill('中文資料夾 abc')
    await expectCode(folder, { chinese: true }, jhengHei)

    // The folder picker, opened at the work folder.
    await folder.fill(work)
    await dialog.getByTestId('browse-working-folder').click()
    const picker = page.getByRole('dialog', { name: 'Choose a folder' })
    await expect(picker).toBeVisible()
    const entry = picker.getByTestId('folder-entry').filter({ hasText: '中文資料夾' })
    await expectChinese(entry, 'Regular', jhengHei)
    await entry.click()
    await expect(picker.locator('#folder-path')).toHaveValue(/中文資料夾$/)
    await expectCode(picker.locator('#folder-path'), { chinese: true }, jhengHei)
    await expectCode(picker.locator('span.font-mono').filter({ hasText: '中文資料夾' }), { chinese: true }, jhengHei)
    const drives = picker.getByRole('group', { name: 'Drives' })
    if ((await drives.count()) > 0) {
      await expectCode(drives.getByRole('button').first(), { chinese: false }, jhengHei)
    }
    await picker.getByRole('button', { name: 'Cancel' }).click()
    await expect(picker).toBeHidden()
    await escapeFrom(page, dialog)

    expectFontRequests(urls)
  })

  test('Chinese in answers, code and tool cards', async ({ page, context }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write'])
    writeScript({ live: { prompts: [{ steps: [text('m1', markdown), ...toolSteps, done] }] } })
    const urls = requestsOf(page)
    await signIn(page)
    const jhengHei = await windowsFontChecks(page)
    await addAgent(page, '~/.claude-e2e', AGENT)
    await newSession(page, 'go')

    // The answer, once all of it is shown (the turn folds as it ends: opened).
    await expect(contentOf(page).getByTestId('turn-summary')).toBeVisible()
    await unfold(page)
    const reply = contentOf(page).locator('[data-item=assistant]')
    const english = reply.locator('p').filter({ hasText: 'Plain English words.' })
    await expect(english).toBeVisible()
    await expectChinese(reply.locator('h1'), 'Bold', jhengHei)
    await expectChinese(reply.locator('p').filter({ hasText: /^一般段落的中文$/ }), 'Regular', jhengHei)
    await expectChinese(reply.locator('strong'), 'Bold', jhengHei)
    await expectChinese(reply.locator('th').first(), 'Bold', jhengHei)
    await expectCode(reply.locator(':not(pre) > code'), { chinese: true }, jhengHei)
    await expectCode(reply.locator('.code-block pre'), { chinese: true }, jhengHei)
    await expectCode(reply.locator('.code-lang'), { chinese: false }, jhengHei)
    await expectPlexSans(english)

    // The tool cards.
    const tools = contentOf(page).getByTestId('tool')
    await expect(tools).toHaveCount(2)
    const [edit, run] = [tools.nth(0), tools.nth(1)]
    await expect(edit).toHaveAttribute('data-state', 'done')
    await expect(run).toHaveAttribute('data-state', 'done')
    await expectCode(edit.getByTestId('tool-target'), { chinese: true }, jhengHei)
    await expectCode(run.getByTestId('tool-target'), { chinese: true }, jhengHei)
    await expectCode(edit.getByTestId('tool-diffstat'), { chinese: false }, jhengHei)
    await run.getByRole('button', { expanded: false }).click()
    await expectCode(run.getByTestId('tool-body').locator('pre'), { chinese: true }, jhengHei)

    // Ligatures only change how code looks: copying gives the characters as written.
    await reply.getByRole('button', { name: 'Copy code' }).click()
    await expect(reply.locator('.code-block button')).toContainText('Copied')
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(CODE)
    await run.getByRole('button', { name: 'Copy tool output' }).click()
    await expect(run.getByRole('button', { name: 'Copy tool output' })).toContainText('Copied')
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(OUTPUT)

    expectFontRequests(urls)
  })

  test('code falls back to a system monospace font without JetBrains Mono', async ({ page }) => {
    writeScript({ live: { prompts: [{ steps: [text('m1', codeBlock), done] }] } })
    const urls = requestsOf(page)
    await page.route(/jetbrains-mono/, (route) => route.abort())
    await signIn(page)
    const jhengHei = await windowsFontChecks(page)
    await addAgent(page, '~/.claude-e2e', AGENT)
    await newSession(page, 'go')

    const fonts = await fontsOf(contentOf(page).locator('[data-item=assistant] .code-block pre'))
    expect(fonts.length).toBeGreaterThan(0)
    expect(fonts.filter((f) => f.isCustomFont), 'no bundled font').toEqual([])
    if (jhengHei) {
      const all = names(fonts)
      expect(all.filter((n) => !n.startsWith('Consolas') && n !== 'MicrosoftJhengHeiRegular')).toEqual([])
      expect(all.some((n) => n.startsWith('Consolas')), 'English in Consolas').toBe(true)
      expect(all.includes('MicrosoftJhengHeiRegular'), 'Chinese in JhengHei').toBe(true)
    }

    expectFontRequests(urls)
  })
})

test('the build ships JetBrains Mono and no Noto Sans TC or IBM Plex Mono', () => {
  // cargo xtask e2e builds web/dist before it runs these tests.
  const files = readdirSync(new URL('../dist/assets', import.meta.url))
  expect(files.some((f) => f.includes('jetbrains-mono') && f.endsWith('.woff2'))).toBe(true)
  expect(files.filter((f) => /noto-sans-tc|ibm-plex-mono/.test(f))).toEqual([])
})
