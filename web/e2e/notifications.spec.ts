import { createECDH, randomBytes } from 'node:crypto'
import { mkdirSync, rmSync } from 'node:fs'
import { createServer, type Server } from 'node:http'
import type { AddressInfo } from 'node:net'
import { join } from 'node:path'
import { expect, type Browser, type BrowserContext, type Page } from '@playwright/test'
import {
  addAgent,
  removeAgents,
  sidebarOf,
  signIn,
  startConversation,
  test,
  work,
  writeScript,
} from './helpers'

// Turning notifications on and off (PRD-25) in a real browser against a real core: the core
// keeps the subscription, sends the test notice and a turn's notice to a push service, and lists
// each device's `notifications`; the browser keeps what it remembers across a reload. The push
// service is a server of this spec on 127.0.0.1 (the e2e core may post to it over http). The
// browser's permission and push subscription are stand-ins (an init script): a real one would
// need a real push service. What each piece decides on its own is vitest's (notifications.test.ts,
// devices.test.ts); here they are joined. Each test leaves signed out of every context it opened,
// without its agent, with the script empty and its folder deleted.
const AGENT = 'e2e notifications'
const root = join(work, 'notifications-e2e')
// How long a push may take to reach the push service.
const pushed = { timeout: 15_000 }

const done = { type: 'turn_ended', data: { reason: 'done' } }
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const live = { prompts: [{ steps: [text('m1', 'OK.'), done] }] }

// The push service: every POST it got, by path, and what it answers on a path (201 by default).
let server: Server
let port = 0
const received: string[] = []
const answers = new Map<string, number>()

test.beforeAll(async () => {
  server = createServer((req, res) => {
    req.resume()
    req.on('end', () => {
      const path = req.url ?? ''
      if (req.method === 'POST') received.push(path)
      res.statusCode = answers.get(path) ?? 201
      res.end()
    })
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  port = (server.address() as AddressInfo).port
})

test.afterAll(async () => {
  await new Promise<void>((resolve) => server.close(() => resolve()))
})

let contexts: BrowserContext[] = []

test.beforeEach(() => {
  mkdirSync(root, { recursive: true })
})

test.afterEach(async () => {
  // Signing out ends each sign-in, and its subscription with it.
  for (const context of contexts) {
    for (const page of context.pages()) {
      await page.request.post('/api/auth/logout', { headers: { 'Content-Type': 'application/json' } })
    }
    await context.close()
  }
  contexts = []
  answers.clear()
  writeScript({})
  await removeAgents((name) => name === AGENT)
  rmSync(root, { recursive: true, force: true, maxRetries: 5 })
})

const base64url = (bytes: Buffer) => bytes.toString('base64url')

/** What the init script is given: this browser's push subscription. */
interface FakeSubscription {
  endpoint: string
  p256dh: string
  auth: string
}

/**
 * Runs in the page before its own scripts: the permission and the push subscription as a browser
 * would keep them, in the address's `localStorage` (so that they stay across a reload), and the
 * number of times the permission was asked (`window.__e2eAsked`). `unsubscribe` fails while
 * `localStorage.__e2eUnsubscribeFails` is `1`.
 */
function fakeBrowser({ endpoint, p256dh, auth }: FakeSubscription) {
  if (typeof window === 'undefined' || typeof Notification === 'undefined') return
  const PERMISSION = '__e2ePermission'
  const SUBSCRIBED = '__e2eFakePushSub'
  // The key the subscription was made with, as hex, kept like the subscription.
  const MADE_WITH = '__e2eFakePushKey'
  const w = window as unknown as { __e2eAsked: number }
  w.__e2eAsked = 0
  Object.defineProperty(Notification, 'permission', {
    configurable: true,
    get: () => localStorage.getItem(PERMISSION) ?? 'default',
  })
  Notification.requestPermission = async () => {
    w.__e2eAsked++
    localStorage.setItem(PERMISSION, 'granted')
    return 'granted'
  }
  const subscription = {
    endpoint,
    expirationTime: null,
    get options() {
      const hex = localStorage.getItem(MADE_WITH)
      const key = hex === null ? null : new Uint8Array(hex.match(/../g)!.map((h) => parseInt(h, 16)))
      return { userVisibleOnly: true, applicationServerKey: key === null ? null : key.buffer }
    },
    getKey: () => null,
    toJSON: () => ({ endpoint, expirationTime: null, keys: { p256dh, auth } }),
    unsubscribe: async () => {
      if (localStorage.getItem('__e2eUnsubscribeFails') === '1') {
        throw new DOMException('The subscription stays.', 'InvalidStateError')
      }
      localStorage.removeItem(SUBSCRIBED)
      localStorage.removeItem(MADE_WITH)
      return true
    },
  }
  const manager = PushManager.prototype as unknown as {
    getSubscription(): Promise<unknown>
    subscribe(options: unknown): Promise<unknown>
  }
  manager.getSubscription = async () =>
    localStorage.getItem(SUBSCRIBED) === '1' ? subscription : null
  manager.subscribe = async (options: unknown) => {
    const key = new Uint8Array((options as { applicationServerKey: Uint8Array }).applicationServerKey)
    localStorage.setItem(MADE_WITH, Array.from(key, (b) => b.toString(16).padStart(2, '0')).join(''))
    localStorage.setItem(SUBSCRIBED, '1')
    return subscription
  }
}

interface Device {
  page: Page
  /** The device's name in the list (set by the test: every context has the same browser). */
  name: string
  /** How many pushes the push service got for this device. */
  pushes(): number
}

/**
 * A new browser (context) signed in, with a subscription of its own: a real P-256 public key,
 * as the core encrypts for it. Renamed `name` in the list.
 */
async function device(browser: Browser, name: string): Promise<Device> {
  const path = `/push/${encodeURIComponent(name)}`
  const fake: FakeSubscription = {
    endpoint: `http://127.0.0.1:${port}${path}`,
    p256dh: base64url(createECDH('prime256v1').generateKeys()),
    auth: base64url(randomBytes(16)),
  }
  const context = await browser.newContext()
  contexts.push(context)
  await context.addInitScript(fakeBrowser, fake)
  const page = await context.newPage()
  await signIn(page)
  await rename(page, name)
  return { page, name, pushes: () => received.filter((p) => p === path).length }
}

/** Renames this page's device in the list. */
async function rename(page: Page, name: string) {
  const state = await page.request.get('/api/auth/state')
  const { device } = (await state.json()) as { device: { id: string } }
  const res = await page.request.patch(`/api/devices/${device.id}`, {
    data: { name },
    headers: { 'Content-Type': 'application/json' },
  })
  expect(res.ok()).toBe(true)
}

/** Opens Devices from the sidebar; answers the dialog. */
async function openDevices(page: Page) {
  await sidebarOf(page).getByTestId('devices').click()
  const dialog = page.getByRole('dialog', { name: 'Devices' })
  await expect(dialog).toBeVisible()
  return dialog
}

async function closeDevices(page: Page) {
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog', { name: 'Devices' })).toBeHidden()
}

const thisRow = (page: Page) =>
  page.getByTestId('device').filter({ has: page.getByTestId('device-this') })
const rowOf = (page: Page, name: string) =>
  page.getByTestId('device').filter({ has: page.getByTestId('device-name').getByText(name, { exact: true }) })

/** Turns notifications on in this device's row and waits for the test notice to arrive. */
async function turnOn(d: Device) {
  const before = d.pushes()
  await openDevices(d.page)
  await thisRow(d.page).getByTestId('notifications-turn-on').click()
  await expect(thisRow(d.page).getByTestId('device-notifications')).toHaveText('Notifications on')
  await expect.poll(() => d.pushes(), pushed).toBe(before + 1)
  await closeDevices(d.page)
}

/** What `seer`'s Devices says of `d`. */
async function seenFrom(seer: Page, d: Device, expected: string) {
  await openDevices(seer)
  await expect(rowOf(seer, d.name).getByTestId('device-notifications')).toHaveText(expected)
  await closeDevices(seer)
}

/** Has a new conversation's first turn end, from `page` (the agent must be there). */
async function turnEnds(page: Page) {
  await startConversation(page, root, 'hello')
  await expect(page).toHaveURL(/\/sessions\/[^/?]+$/)
}

/**
 * Waits until `gets` got one more push (the turn's), then checks that `not` got none: the push
 * to the other device marks the moment.
 */
async function onlyTo(gets: Device, not: Device, act: () => Promise<void>) {
  const got = gets.pushes()
  const none = not.pushes()
  await act()
  await expect.poll(() => gets.pushes(), pushed).toBe(got + 1)
  expect(not.pushes()).toBe(none)
}

const asked = (page: Page) =>
  page.evaluate(() => (window as unknown as { __e2eAsked: number }).__e2eAsked)

test('turning on sends a test and shows on everywhere', async ({ browser }) => {
  const a = await device(browser, 'e2e notify on A')
  const b = await device(browser, 'e2e notify on B')
  // Signing in, opening the Hub and opening Devices ask nothing (PRD-25 acceptance 12): only the
  // button does.
  await openDevices(a.page)
  await expect(thisRow(a.page).getByTestId('device-notifications')).toHaveText('Notifications off')
  await expect(thisRow(a.page).getByTestId('notifications-turn-on')).toBeVisible()
  expect(await asked(a.page)).toBe(0)
  await closeDevices(a.page)
  await turnOn(a)
  expect(await asked(a.page)).toBe(1)
  await openDevices(a.page)
  await expect(thisRow(a.page).getByTestId('device-notifications')).toHaveText('Notifications on')
  await expect(thisRow(a.page).getByTestId('notifications-turn-off')).toHaveText('Turn off')
  await closeDevices(a.page)
  await seenFrom(b.page, a, 'Notifications on')
})

test('turning off stops the pushes', async ({ browser }) => {
  writeScript({ live })
  const a = await device(browser, 'e2e notify off A')
  const b = await device(browser, 'e2e notify off B')
  await addAgent(b.page, '~/.claude-e2e', AGENT)
  await turnOn(a)
  await turnOn(b)
  await openDevices(a.page)
  await thisRow(a.page).getByTestId('notifications-turn-off').click()
  await expect(thisRow(a.page).getByTestId('device-notifications')).toHaveText('Notifications off')
  await expect(thisRow(a.page).getByTestId('notifications-turn-on')).toBeVisible()
  await closeDevices(a.page)
  await seenFrom(b.page, a, 'Notifications off')
  await onlyTo(b, a, () => turnEnds(b.page))
})

test('a signed-out device gets nothing, and signing in again connects by itself', async ({
  browser,
}) => {
  writeScript({ live })
  const a = await device(browser, 'e2e notify again A')
  const b = await device(browser, 'e2e notify again B')
  await addAgent(b.page, '~/.claude-e2e', AGENT)
  await turnOn(a)
  await turnOn(b)
  await sidebarOf(a.page).getByRole('button', { name: 'Sign out' }).click()
  await expect(a.page).toHaveURL(/\/login$/)
  // Signed out, the browser still remembers turning them on and keeps its subscription; the core
  // sends it nothing.
  expect(
    await a.page.evaluate(() => [
      localStorage.getItem('alweice-hub-notifications'),
      localStorage.getItem('__e2eFakePushSub'),
    ]),
  ).toEqual(['on', '1'])
  await onlyTo(b, a, () => turnEnds(b.page))
  // The same browser signs in again: connected without pressing anything.
  await signIn(a.page)
  await openDevices(a.page)
  await expect(thisRow(a.page).getByTestId('device-notifications')).toHaveText('Notifications on')
  await closeDevices(a.page)
  await onlyTo(a, b, async () => {
    await sidebarOf(b.page).getByRole('button', { name: 'Sign out' }).click()
    await expect(b.page).toHaveURL(/\/login$/)
    await turnEnds(a.page)
  })
  // Signing in again asked nothing (counted since that page loaded).
  expect(await asked(a.page)).toBe(0)
})

test('a dropped subscription stays stopped', async ({ browser }) => {
  writeScript({ live })
  const a = await device(browser, 'e2e notify gone A')
  const b = await device(browser, 'e2e notify gone B')
  await addAgent(b.page, '~/.claude-e2e', AGENT)
  await turnOn(a)
  await turnOn(b)
  // The push service now says A's subscription is gone; the turn's push to A gets that answer.
  answers.set(`/push/${encodeURIComponent(a.name)}`, 410)
  const toA = a.pushes()
  const toB = b.pushes()
  await turnEnds(b.page)
  await expect.poll(() => a.pushes(), pushed).toBe(toA + 1)
  await expect.poll(() => b.pushes(), pushed).toBe(toB + 1)
  for (let i = 0; i < 2; i++) {
    await a.page.reload()
    await expect(sidebarOf(a.page)).toBeVisible()
    await openDevices(a.page)
    await expect(thisRow(a.page).getByTestId('notifications-stopped')).toHaveText(
      'Notifications stopped on this device.',
    )
    await expect(thisRow(a.page).getByTestId('device-notifications')).toHaveText('Notifications off')
    await expect(thisRow(a.page).getByTestId('notifications-turn-on')).toBeVisible()
    await closeDevices(a.page)
  }
  await seenFrom(b.page, a, 'Notifications off')
})

test('off stays off even if the browser kept the subscription', async ({ browser }) => {
  writeScript({ live })
  const a = await device(browser, 'e2e notify kept A')
  const b = await device(browser, 'e2e notify kept B')
  await addAgent(b.page, '~/.claude-e2e', AGENT)
  await turnOn(a)
  await turnOn(b)
  await a.page.evaluate(() => localStorage.setItem('__e2eUnsubscribeFails', '1'))
  await openDevices(a.page)
  await thisRow(a.page).getByTestId('notifications-turn-off').click()
  await expect(thisRow(a.page).getByTestId('device-notifications')).toHaveText('Notifications off')
  await closeDevices(a.page)
  // The browser still has it.
  expect(await a.page.evaluate(() => localStorage.getItem('__e2eFakePushSub'))).toBe('1')
  await a.page.reload()
  await expect(sidebarOf(a.page)).toBeVisible()
  await openDevices(a.page)
  await expect(thisRow(a.page).getByTestId('device-notifications')).toHaveText('Notifications off')
  await expect(thisRow(a.page).getByTestId('notifications-turn-on')).toBeVisible()
  await closeDevices(a.page)
  await onlyTo(b, a, () => turnEnds(b.page))
})
