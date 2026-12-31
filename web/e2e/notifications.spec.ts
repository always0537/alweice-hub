import { createECDH, randomBytes } from 'node:crypto'
import { createServer, type Server } from 'node:http'
import type { AddressInfo } from 'node:net'
import { expect, type Browser, type BrowserContext, type Page } from '@playwright/test'
import { closeSettings, openSettings, signIn, test } from './helpers'
const pushed = { timeout: 15_000 }

let server: Server
let port = 0
const received: string[] = []

test.beforeAll(async () => {
  server = createServer((req, res) => {
    req.resume()
    req.on('end', () => {
      const path = req.url ?? ''
      if (req.method === 'POST') received.push(path)
      res.statusCode = 201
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

test.afterEach(async () => {
  for (const context of contexts) {
    for (const page of context.pages()) {
      await page.request.post('/api/auth/logout', { headers: { 'Content-Type': 'application/json' } })
    }
    await context.close()
  }
  contexts = []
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

async function seenFrom(seer: Page, d: Device, expected: string) {
  await openSettings(seer, 'devices')
  await expect(rowOf(seer, d.name).getByTestId('device-notifications')).toHaveText(expected)
  await closeSettings(seer)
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
