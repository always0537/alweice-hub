import { createECDH, randomBytes } from 'node:crypto'
import { mkdirSync, rmSync } from 'node:fs'
import { createServer, type Server } from 'node:http'
import type { AddressInfo } from 'node:net'
import { join } from 'node:path'
import { expect, type Browser, type BrowserContext, type Page } from '@playwright/test'
import {
  addAgent,
  closeSettings,
  openSettings,
  removeAgents,
  sidebarOf,
  signIn,
  signOut,
  startConversation,
  test,
  work,
  writeScript,
} from './helpers'

const AGENT = 'e2e notifications'
const root = join(work, 'notifications-e2e')
const pushed = { timeout: 15_000 }

const done = { type: 'turn_ended', data: { reason: 'done' } }
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const live = { prompts: [{ steps: [text('m1', 'OK.'), done] }] }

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

interface FakeSubscription {
  endpoint: string
  p256dh: string
  auth: string
}

function fakeBrowser({ endpoint, p256dh, auth }: FakeSubscription) {
  if (typeof window === 'undefined' || typeof Notification === 'undefined') return
  const PERMISSION = '__e2ePermission'
  const SUBSCRIBED = '__e2eFakePushSub'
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
  name: string
  pushes(): number
}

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

async function rename(page: Page, name: string) {
  const state = await page.request.get('/api/auth/state')
  const { device } = (await state.json()) as { device: { id: string } }
  const res = await page.request.patch(`/api/devices/${device.id}`, {
    data: { name },
    headers: { 'Content-Type': 'application/json' },
  })
  expect(res.ok()).toBe(true)
}

const rowOf = (page: Page, name: string) =>
  page.getByTestId('device').filter({ has: page.getByTestId('device-name').getByText(name, { exact: true }) })

async function turnOn(d: Device) {
  const before = d.pushes()
  await openSettings(d.page, 'thisDevice')
  await d.page.getByTestId('notifications-turn-on').click()
  await expect(d.page.getByTestId('notifications-turn-off')).toBeEnabled()
  await expect.poll(() => d.pushes(), pushed).toBe(before + 1)
  await closeSettings(d.page)
}

async function turnOff(d: Device) {
  await openSettings(d.page, 'thisDevice')
  await d.page.getByTestId('notifications-turn-off').click()
  await expect(d.page.getByTestId('notifications-turn-on')).toBeVisible()
  await closeSettings(d.page)
}

async function seenFrom(seer: Page, d: Device, expected: string) {
  await openSettings(seer, 'devices')
  await expect(rowOf(seer, d.name).getByTestId('device-notifications')).toHaveText(expected)
  await closeSettings(seer)
}

async function turnEnds(page: Page) {
  await startConversation(page, root, 'hello')
  await expect(page).toHaveURL(/\/sessions\/[^/?]+$/)
}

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
  await seenFrom(a.page, a, 'Notifications off')
  await openSettings(a.page, 'thisDevice')
  await expect(a.page.getByTestId('notifications-turn-on')).toBeVisible()
  expect(await asked(a.page)).toBe(0)
  await closeSettings(a.page)
  await turnOn(a)
  expect(await asked(a.page)).toBe(1)
  await openSettings(a.page, 'thisDevice')
  await expect(a.page.getByTestId('notifications-turn-off')).toHaveText('Turn off')
  await closeSettings(a.page)
  await seenFrom(a.page, a, 'Notifications on')
  await seenFrom(b.page, a, 'Notifications on')
})

test('turning off stops the pushes', async ({ browser }) => {
  writeScript({ live })
  const a = await device(browser, 'e2e notify off A')
  const b = await device(browser, 'e2e notify off B')
  await addAgent(b.page, '~/.claude-e2e', AGENT)
  await turnOn(a)
  await turnOn(b)
  await turnOff(a)
  await seenFrom(a.page, a, 'Notifications off')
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
  await signOut(a.page)
  await expect(a.page).toHaveURL(/\/login$/)
  expect(
    await a.page.evaluate(() => [
      localStorage.getItem('alweice-hub-notifications'),
      localStorage.getItem('__e2eFakePushSub'),
    ]),
  ).toEqual(['on', '1'])
  await onlyTo(b, a, () => turnEnds(b.page))
  await signIn(a.page)
  await openSettings(a.page, 'devices')
  await expect(
    a.page
      .getByTestId('device')
      .filter({ has: a.page.getByTestId('device-this') })
      .getByTestId('device-notifications'),
  ).toHaveText('Notifications on')
  await closeSettings(a.page)
  await onlyTo(a, b, async () => {
    await signOut(b.page)
    await expect(b.page).toHaveURL(/\/login$/)
    await turnEnds(a.page)
  })
  expect(await asked(a.page)).toBe(0)
})

test('a dropped subscription stays stopped', async ({ browser }) => {
  writeScript({ live })
  const a = await device(browser, 'e2e notify gone A')
  const b = await device(browser, 'e2e notify gone B')
  await addAgent(b.page, '~/.claude-e2e', AGENT)
  await turnOn(a)
  await turnOn(b)
  answers.set(`/push/${encodeURIComponent(a.name)}`, 410)
  const toA = a.pushes()
  const toB = b.pushes()
  await turnEnds(b.page)
  await expect.poll(() => a.pushes(), pushed).toBe(toA + 1)
  await expect.poll(() => b.pushes(), pushed).toBe(toB + 1)
  for (let i = 0; i < 2; i++) {
    await a.page.reload()
    await expect(sidebarOf(a.page)).toBeVisible()
    await openSettings(a.page, 'thisDevice')
    await expect(a.page.getByTestId('notifications-stopped')).toHaveText(
      'Notifications stopped on this device.',
    )
    await expect(a.page.getByTestId('notifications-turn-on')).toBeVisible()
    await closeSettings(a.page)
    await seenFrom(a.page, a, 'Notifications off')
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
  await turnOff(a)
  expect(await a.page.evaluate(() => localStorage.getItem('__e2eFakePushSub'))).toBe('1')
  await a.page.reload()
  await expect(sidebarOf(a.page)).toBeVisible()
  await openSettings(a.page, 'thisDevice')
  await expect(a.page.getByTestId('notifications-turn-on')).toBeVisible()
  await closeSettings(a.page)
  await seenFrom(a.page, a, 'Notifications off')
  await onlyTo(b, a, () => turnEnds(b.page))
})
