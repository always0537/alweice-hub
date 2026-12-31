import { expect, type Page } from '@playwright/test'
import {
  addAgent,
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

const done = { type: 'turn_ended', data: { reason: 'done' } }
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })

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
