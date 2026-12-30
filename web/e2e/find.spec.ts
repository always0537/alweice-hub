import { expect, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  freshLog,
  lastFolderFilledIn,
  openNewConversation,
  removeAgents,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

const AGENT = 'e2e find'

const S_OLD = '99999999-9999-4999-8999-999999999991'

const done = { type: 'turn_ended', data: { reason: 'done' } }
const failed = (message: string) => ({ type: 'turn_ended', data: { reason: 'error', message } })
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const call = (toolCallId: string, target: string, kind = 'execute') => ({
  type: 'tool_call',
  data: { toolCallId, title: target, kind, target, input: null, diff: null, truncated: false },
})
const result = (toolCallId: string, ok = true, output = 'fine') => ({
  type: 'tool_result',
  data: { toolCallId, ok, output, diff: null, title: null, kind: null, target: null, truncated: false },
})
const permission = {
  type: 'request',
  data: {
    requestId: 'r1',
    kind: 'permission',
    title: 'Edit platypus.txt',
    body: null,
    options: [
      { id: 'allow', label: 'Allow once' },
      { id: 'deny', label: 'Deny' },
    ],
  },
}

const user = (t: string) => ({ type: 'user', text: t })
const assistant = (t: string, messageId: string) => ({ type: 'assistant', text: t, messageId })
const tool = (
  toolCallId: string,
  target: string,
  kind: string,
  output: string | null,
  diff: { path: string; oldText: string | null; newText: string } | null = null,
) => ({
  type: 'tool',
  title: target,
  ok: true,
  toolCallId,
  kind,
  target,
  input: null,
  output,
  diff,
  truncated: false,
})

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')
const barOf = (page: Page) => page.getByTestId('find-bar')
const countOf = (page: Page) => page.getByTestId('find-count')

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

async function newSession(page: Page, first: string) {
  const dialog = await openNewConversation(page)
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await page.getByTestId('chat-input').fill(first)
  await page.getByTestId('chat-input').press('Enter')
}

/** Registered after the page's own listener, so it sees whether the page took the key. */
async function watchKeys(page: Page) {
  await page.evaluate(() =>
    window.addEventListener('keydown', (e) => {
      ;(window as unknown as { __lastPrevented: boolean }).__lastPrevented = e.defaultPrevented
    }),
  )
}

async function pressed(page: Page, key: string): Promise<boolean> {
  await page.evaluate(() => {
    ;(window as unknown as { __lastPrevented: boolean | null }).__lastPrevented = null
  })
  await page.keyboard.press(key)
  return page.evaluate(() => (window as unknown as { __lastPrevented: boolean }).__lastPrevented)
}

const highlighted = (page: Page, name: string) =>
  page.evaluate((name) => CSS.highlights.get(name)?.size ?? null, name)

const onPage = (page: Page, query: string) =>
  contentOf(page).evaluate((root, query) => {
    let n = 0
    for (const el of root.querySelectorAll('[data-find]')) {
      const copy = el.cloneNode(true) as Element
      for (const head of copy.querySelectorAll('.code-head')) head.remove()
      const shown = (copy.textContent ?? '').toLowerCase()
      for (let at = shown.indexOf(query.toLowerCase()); at >= 0; at = shown.indexOf(query.toLowerCase(), at + 1)) n++
    }
    return n
  }, query)

async function find(page: Page, query: string) {
  await page.getByTestId('find-input').fill(query)
}

test('ctrl+f opens the find bar', async ({ page }) => {
  writeScript({
    log: freshLog('find-keys'),
    live: { prompts: [{ steps: [text('m1', 'A needle, and one more needle.'), done] }] },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Find the needle')
  await expect(contentOf(page).getByText('A needle, and one more needle.')).toBeVisible()
  await expect(page.getByTestId('working')).toHaveCount(0)
  await watchKeys(page)

  expect(await pressed(page, 'Control+F')).toBe(true)
  await expect(barOf(page)).toBeVisible()
  await expect(page.getByTestId('find-input')).toBeFocused()
  await find(page, 'needle')
  await expect(countOf(page)).toHaveText('1/3')
  await page.keyboard.press('Enter')
  await expect(countOf(page)).toHaveText('2/3')
  await page.keyboard.press('Enter')
  await expect(countOf(page)).toHaveText('3/3')
  await page.keyboard.press('Enter')
  await expect(countOf(page)).toHaveText('1/3')
  await page.keyboard.press('Shift+Enter')
  await expect(countOf(page)).toHaveText('3/3')
  await expect.poll(() => highlighted(page, 'find-current')).toBe(1)
  await expect.poll(() => highlighted(page, 'find-all')).toBe(3)
  await page.keyboard.press('Escape')
  await expect(barOf(page)).toHaveCount(0)
  expect(await highlighted(page, 'find-all')).toBeNull()
  expect(await highlighted(page, 'find-current')).toBeNull()

  await page.evaluate(() => {
    const input = document.createElement('input')
    input.id = 'outside'
    document.body.appendChild(input)
    input.focus()
  })
  expect(await pressed(page, 'Control+F')).toBe(false)
  await expect(barOf(page)).toHaveCount(0)
  await page.evaluate(() => document.getElementById('outside')?.remove())

  await page.getByTestId('more').click()
  await expect(page.getByTestId('more-menu')).toBeVisible()
  expect(await pressed(page, 'Control+F')).toBe(false)
  await expect(barOf(page)).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('more-menu')).toBeHidden()
  expect(await pressed(page, 'Control+F')).toBe(true)
  await expect(barOf(page)).toBeVisible()
  await expect(page.getByTestId('find-input')).toHaveValue('needle')
  expect(
    await page.getByTestId('find-input').evaluate((el: HTMLInputElement) => [el.selectionStart, el.selectionEnd]),
  ).toEqual([0, 6])

  await page.goto('/')
  await expect(contentOf(page)).toBeVisible()
  await expect(page.getByTestId('conversation')).toHaveCount(0)
  await watchKeys(page)
  expect(await pressed(page, 'Control+F')).toBe(false)
  await expect(barOf(page)).toHaveCount(0)
})

test('cmd+f on a mac', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'platform', { get: () => 'MacIntel' })
    Object.defineProperty(navigator, 'userAgentData', { get: () => undefined })
  })
  writeScript({
    log: freshLog('find-mac'),
    live: { prompts: [{ steps: [text('m1', 'Found it.'), done] }] },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Look for it')
  await expect(contentOf(page).getByText('Found it.')).toBeVisible()
  await watchKeys(page)

  expect(await pressed(page, 'Control+F')).toBe(false)
  await expect(barOf(page)).toHaveCount(0)
  expect(await pressed(page, 'Meta+F')).toBe(true)
  await expect(barOf(page)).toBeVisible()
  await find(page, 'found')
  await expect(countOf(page)).toHaveText('1/1')
})

test('find reaches text in a shut group and skips what it should', async ({ page }) => {
  const later = Math.floor(Date.now() / 1000) + 3600
  const items = [
    user('Look at the zebrafish'),
    assistant('Reading the zebrafish module first.', 'h1'),
    tool('c1', 'cargo build --release', 'execute', 'quokka finished'),
    tool('c2', 'src/main.rs', 'edit', null, { path: 'src/main.rs', oldText: 'a\n', newText: 'wombat\n' }),
    assistant(
      'The **zebrafish** fix is in; see [the docs](https://linkonly.test/page).\n\n```rust\nlet codeword = 1;\n```\n',
      'h2',
    ),
  ]
  writeScript({
    log: freshLog('find-folded'),
    existing: [{ agentSessionId: S_OLD, title: 'Zebrafish', updatedAt: later }],
    history: { [S_OLD]: { items, title: 'Zebrafish', updatedAt: later } },
  })
  await signedInWithAgent(page)
  await addExisting(page, 'Zebrafish')
  const group = contentOf(page).getByTestId('group-summary')
  await expect(group).toHaveAttribute('aria-expanded', 'false')

  await page.getByTestId('content').getByTestId('item-text').first().click()
  await page.keyboard.press('Control+F')
  await expect(barOf(page)).toBeVisible()

  await find(page, 'zebrafish')
  await expect(countOf(page)).toHaveText('1/3')
  expect(await onPage(page, 'zebrafish')).toBe(3)
  await expect.poll(() => highlighted(page, 'find-all')).toBe(3)
  await expect.poll(() => highlighted(page, 'find-current')).toBe(1)

  await page.keyboard.press('Enter')
  await expect(countOf(page)).toHaveText('2/3')
  await expect(contentOf(page).getByText('Reading the zebrafish module first.')).toBeInViewport()
  await expect(group).toHaveAttribute('aria-expanded', 'false')

  await find(page, 'release')
  await expect(countOf(page)).toHaveText('1/1')
  await expect(group).toHaveAttribute('aria-expanded', 'true')
  await expect(contentOf(page).getByText('cargo build --release', { exact: true }).first()).toBeVisible()
  await find(page, 'codeword')
  await expect(countOf(page)).toHaveText('1/1')
  for (const skipped of ['quokka', 'wombat', '**', 'linkonly', 'Copy code', 'Run', 'command', 'edit']) {
    await find(page, skipped)
    await expect(countOf(page), skipped).toHaveText('No results')
  }

  await page.keyboard.press('Escape')
  await expect(group).toHaveAttribute('aria-expanded', 'true')
})

test('find reaches answered requests and notices', async ({ page }) => {
  writeScript({
    log: freshLog('find-live'),
    live: {
      prompts: [{ steps: [permission] }],
      answers: [{ match: 'allow', steps: [failed('kangaroo exploded')] }],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Go')
  const card = contentOf(page).getByTestId('request')
  await card.getByRole('button', { name: 'Allow once' }).click()
  await expect(card).toHaveCount(0)
  await expect(contentOf(page).getByTestId('notice')).toContainText('kangaroo exploded')

  await page.getByTestId('notice').click()
  await page.keyboard.press('Control+F')
  await expect(barOf(page)).toBeVisible()
  for (const [query, count] of [
    ['kangaroo', '1/1'],
    ['platypus', '1/1'],
    ['allow once', '1/1'],
    ['deny', 'No results'],
  ]) {
    await find(page, query)
    await expect(countOf(page), query).toHaveText(count)
  }
})

test('find opens a shut group to reach a match', async ({ page }) => {
  writeScript({
    log: freshLog('find-one-group'),
    live: {
      prompts: [{ steps: [call('c1', 'cargo build'), result('c1'), permission] }],
      answers: [{ match: 'allow', steps: [call('c2', 'cargo clippy'), result('c2'), done] }],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Build it')
  const card = contentOf(page).getByTestId('request')
  await card.getByRole('button', { name: 'Allow once' }).click()
  await expect(card).toHaveCount(0)
  await expect(page.getByTestId('working')).toHaveCount(0)
  const group = contentOf(page).getByTestId('group-summary')
  await expect(group).toHaveAttribute('aria-expanded', 'false')
  await expect(group).toContainText('2 commands')
  await expect(contentOf(page).getByTestId('tool')).toHaveCount(0)

  await contentOf(page).getByTestId('item-text').first().click()
  await page.keyboard.press('Control+F')
  await expect(barOf(page)).toBeVisible()

  await find(page, 'clippy')
  await expect(countOf(page)).toHaveText('1/1')
  await expect(group).toHaveAttribute('aria-expanded', 'true')
  await expect(contentOf(page).getByText('cargo clippy', { exact: true }).first()).toBeVisible()

  await page.keyboard.press('Escape')
  await group.click()
  await expect(group).toHaveAttribute('aria-expanded', 'false')
  await expect(contentOf(page).getByTestId('tool')).toHaveCount(0)
  await page.keyboard.press('Control+F')
  await find(page, 'platypus')
  await expect(countOf(page)).toHaveText('1/1')
  await expect(group).toHaveAttribute('aria-expanded', 'true')
  await expect(contentOf(page).getByTestId('answered-request')).toBeVisible()
})
