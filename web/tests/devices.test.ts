// The device list (PRD-27), in Devices of Settings: listing, renaming and removing; and what This
// device does with it: setting up fingerprint unlock, and notifications (PRD-25). The browser's passkeys are
// tests/credentials.ts' stand-in; its notifications and push subscription are stand-ins below.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { API_VERSION, type Device, type DeviceInfo } from '../src/api'
import { lockState } from '../src/lock'
import { notificationState, STORAGE_KEY } from '../src/notifications'
import { session } from '../src/session'
import { texts } from '../src/texts'
import { openSettings, type SettingsSection, ui } from '../src/ui'
import { CREATED_JSON, cancelled, createAnswers, credentials, REGISTER_OPTIONS, useFakeCredentials } from './credentials'
import {
  answer,
  calls,
  DEVICE,
  error,
  later,
  open,
  openSection,
  router,
  settle,
  signIn,
  state,
  useFakeCore,
  wrapper,
} from './harness'

// The service worker's registration: none (as in jsdom) unless a test gives the browser one.
const fake = vi.hoisted(() => ({ reg: null as unknown }))
vi.mock('../src/swBridge', () => ({ registration: () => Promise.resolve(fake.reg) }))

useFakeCore()
useFakeCredentials()
afterEach(() => {
  fake.reg = null
  for (const name of ['serviceWorker', 'userAgent']) {
    delete (navigator as unknown as Record<string, unknown>)[name]
  }
})

const minutesAgo = (m: number) => Math.floor(Date.now() / 1000) - m * 60

const THIS: Device = {
  id: 'D1',
  name: 'Chrome on Windows',
  thisDevice: true,
  state: 'in_use',
  lastUsedAt: minutesAgo(0),
  passkey: false,
}
const PHONE: Device = {
  id: 'D2',
  name: 'Safari on iPhone',
  thisDevice: false,
  state: 'locked',
  lastUsedAt: minutesAgo(5),
  passkey: true,
}
const OLD: Device = {
  id: 'D3',
  name: 'Unknown device',
  thisDevice: false,
  state: 'in_use',
  lastUsedAt: null,
  passkey: false,
}

const listOf = (...devices: Device[]) => ({ status: 200, body: { devices } })

/** Signed in on `/` on `device` (the auth state's), Settings open at `section`. */
async function openAt(section: SettingsSection, device: Partial<DeviceInfo> = {}) {
  answer('GET /api/auth/state', state(true, true, API_VERSION, { device: { ...DEVICE, ...device } }))
  await open('/')
  openSettings(section)
  await settle()
}
const openDevices = () => openAt('devices')
const openThisDevice = (device?: Partial<DeviceInfo>) => openAt('thisDevice', device)
async function go(section: SettingsSection) {
  await wrapper.get(`[data-test=settings-nav-${section}]`).trigger('click')
  await settle()
}

const dialog = () => wrapper.find('[role=dialog]')
const title = () => document.getElementById(dialog().attributes('aria-labelledby')!)?.textContent
const rows = () => wrapper.findAll('[data-test=device]')
const names = () => wrapper.findAll('[data-test=device-name]').map((n) => n.text())
const notice = () => wrapper.find('[data-test=devices-notice]')
const callsTo = (method: string, path: string) =>
  calls.filter((c) => c.method === method && c.path === path)

describe('the device list', () => {
  it('opens from the sidebar', async () => {
    answer('GET /api/devices', listOf(THIS))
    answer('GET /api/auth/state', state(true, true))
    await open('/')
    expect(callsTo('GET', '/api/devices')).toHaveLength(0)
    await openSection('devices')
    expect([ui.dialog, ui.section]).toEqual(['settings', 'devices'])
    expect(title()).toBe('Settings')
    expect(wrapper.get('[data-test=settings-heading]').text()).toBe('Devices')
    // This device, shown first, read it too.
    expect(callsTo('GET', '/api/devices')).toHaveLength(2)
    expect(rows()).toHaveLength(1)
  })

  it('loading and failing', async () => {
    const first = later()
    answer('GET /api/devices', first.reply)
    await openDevices()
    expect(wrapper.get('[data-test=devices-loading]').text()).toBe('Loading devices…')
    first.give({ status: 500 })
    await settle()
    expect(wrapper.find('[data-test=devices-loading]').exists()).toBe(false)
    expect(wrapper.get('[data-test=devices-failed]').text()).toContain(
      "Couldn't load devices. Try again.",
    )
    // Only the list says so: not the app's "Can't reach".
    expect(session.phase).toBe('ready')
    expect(dialog().exists()).toBe(true)

    answer('GET /api/devices', 'network-error')
    await wrapper.get('[data-test=devices-retry]').trigger('click')
    await settle()
    expect(wrapper.get('[data-test=devices-failed]').text()).toContain(texts.devicesLoadFailed)
    expect(session.phase).toBe('ready')

    answer('GET /api/devices', listOf(THIS, PHONE))
    await wrapper.get('[data-test=devices-retry]').trigger('click')
    await settle()
    expect(wrapper.find('[data-test=devices-failed]').exists()).toBe(false)
    expect(names()).toEqual(['Chrome on Windows', 'Safari on iPhone'])
  })

  it('lists each device', async () => {
    answer('GET /api/devices', listOf(THIS, PHONE, OLD))
    await openDevices()
    // In the order the core gives.
    expect(names()).toEqual(['Chrome on Windows', 'Safari on iPhone', 'Unknown device'])
    const [mine, phone, old] = rows()
    expect(mine!.find('[data-test=device-this]').text()).toBe('This device')
    expect(phone!.find('[data-test=device-this]').exists()).toBe(false)
    expect(old!.find('[data-test=device-this]').exists()).toBe(false)
    const field = (row: typeof mine, name: string) => row!.get(`[data-test=${name}]`).text()
    expect(field(mine, 'device-state')).toBe('In use')
    expect(field(phone, 'device-state')).toBe('Locked')
    expect(field(mine, 'device-last-used')).toBe('Last used just now')
    expect(field(phone, 'device-last-used')).toBe('Last used 5m ago')
    expect(field(old, 'device-last-used')).toBe('Last used: no record yet')
    expect(field(mine, 'device-passkey')).toBe('Fingerprint off')
    expect(field(phone, 'device-passkey')).toBe('Fingerprint on')
    // A name is a button: clicking it renames.
    expect(mine!.get('[data-test=device-name]').element.tagName).toBe('BUTTON')
  })

  it('renames', async () => {
    answer('GET /api/devices', listOf(THIS, PHONE))
    answer('PATCH /api/devices/D2', { status: 200, body: { ...PHONE, name: 'My laptop' } })
    await openDevices()
    await rows()[1]!.get('[data-test=device-name]').trigger('click')
    const input = wrapper.get('[data-test=device-rename-input]')
    expect((input.element as HTMLInputElement).value).toBe('Safari on iPhone')
    await input.setValue('My laptop')
    input.element.closest('form')!.dispatchEvent(new Event('submit'))
    await settle()
    const patch = callsTo('PATCH', '/api/devices/D2')
    expect(patch).toHaveLength(1)
    expect(JSON.parse(patch[0]!.body!)).toEqual({ name: 'My laptop' })
    expect(wrapper.find('[data-test=device-rename-input]').exists()).toBe(false)
    expect(names()).toEqual(['Chrome on Windows', 'My laptop'])
    // Not read again: the answer is the row.
    expect(callsTo('GET', '/api/devices')).toHaveLength(1)

    // Escape: nothing sent.
    await rows()[0]!.get('[data-test=device-name]').trigger('click')
    await wrapper.get('[data-test=device-rename-input]').setValue('Other')
    await wrapper.get('[data-test=device-rename-input]').trigger('keydown', { key: 'Escape' })
    await settle()
    expect(wrapper.find('[data-test=device-rename-input]').exists()).toBe(false)
    expect(callsTo('PATCH', '/api/devices/D1')).toHaveLength(0)
    expect(dialog().exists()).toBe(true)

    // Leaving the field saves it; a name the core refuses says why and stays in the field.
    answer(
      'PATCH /api/devices/D1',
      error(400, 'BAD_REQUEST', 'A device name must be 1 to 60 characters.'),
      { status: 200, body: { ...THIS, name: 'Desk' } },
    )
    await rows()[0]!.get('[data-test=device-name]').trigger('click')
    await wrapper.get('[data-test=device-rename-input]').setValue('')
    await wrapper.get('[data-test=device-rename-input]').trigger('blur')
    await settle()
    expect(callsTo('PATCH', '/api/devices/D1')).toHaveLength(1)
    expect(JSON.parse(callsTo('PATCH', '/api/devices/D1')[0]!.body!)).toEqual({ name: '' })
    expect(wrapper.get('[data-test=device-rename-error]').text()).toBe(
      'A device name must be 1 to 60 characters.',
    )
    expect(wrapper.find('[data-test=device-rename-input]').exists()).toBe(true)
    // Leaving again without a change does not send it again.
    await wrapper.get('[data-test=device-rename-input]').trigger('blur')
    await settle()
    expect(callsTo('PATCH', '/api/devices/D1')).toHaveLength(1)
    await wrapper.get('[data-test=device-rename-input]').setValue('Desk')
    await wrapper.get('[data-test=device-rename-input]').trigger('blur')
    await settle()
    expect(callsTo('PATCH', '/api/devices/D1')).toHaveLength(2)
    expect(names()).toEqual(['Desk', 'My laptop'])
    // This device's new name is the lock screen's at once.
    expect(lockState.device?.name).toBe('Desk')
  })

  it('a save on leaving the field stays with its own row', async () => {
    answer('GET /api/devices', listOf(THIS, PHONE))
    const refused = later()
    answer('PATCH /api/devices/D1', refused.reply)
    await openDevices()
    const input = () => wrapper.find('[data-test=device-rename-input]')
    const editingRow = () => rows().findIndex((r) => r.find('[data-test=device-rename-input]').exists())

    // Leaving row 1's field for row 2's name: row 1's save decides first.
    await rows()[0]!.get('[data-test=device-name]').trigger('click')
    await input().setValue('')
    await input().trigger('blur')
    await rows()[1]!.get('[data-test=device-name]').trigger('click')
    await settle()
    expect(editingRow()).toBe(0)
    refused.give(error(400, 'BAD_REQUEST', 'A device name must be 1 to 60 characters.'))
    await settle()
    expect(editingRow()).toBe(0)
    expect(rows()[0]!.get('[data-test=device-rename-error]').text()).toBe(
      'A device name must be 1 to 60 characters.',
    )

    // A save that works closes its own row's edit; the other row is then free to edit.
    const saved = later()
    answer('PATCH /api/devices/D1', saved.reply)
    await input().setValue('Desk')
    await input().trigger('blur')
    await rows()[1]!.get('[data-test=device-name]').trigger('click')
    saved.give({ status: 200, body: { ...THIS, name: 'Desk' } })
    await settle()
    expect(input().exists()).toBe(false)
    expect(names()).toEqual(['Desk', 'Safari on iPhone'])
    await rows()[1]!.get('[data-test=device-name]').trigger('click')
    expect(editingRow()).toBe(1)

    // A save whose row left edit meanwhile (Remove pressed) only tells, in the notice.
    const late = later()
    answer('PATCH /api/devices/D2', late.reply)
    await input().setValue('')
    await input().trigger('blur')
    await rows()[0]!.get('[data-test=device-remove]').trigger('click')
    late.give(error(400, 'BAD_REQUEST', 'A device name must be 1 to 60 characters.'))
    await settle()
    expect(input().exists()).toBe(false)
    expect(notice().text()).toBe('A device name must be 1 to 60 characters.')
    expect(wrapper.find('[data-test=device-remove-text]').exists()).toBe(true)
  })

  it('rename fails', async () => {
    answer('GET /api/devices', listOf(THIS, PHONE), listOf(THIS))
    answer('PATCH /api/devices/D2', error(404, 'DEVICE_GONE', 'That device is already signed out.'))
    await openDevices()
    await rows()[1]!.get('[data-test=device-name]').trigger('click')
    await wrapper.get('[data-test=device-rename-input]').setValue('My laptop')
    wrapper.get('[data-test=device-rename-input]').element.closest('form')!.dispatchEvent(new Event('submit'))
    await settle()
    expect(notice().text()).toBe("Couldn't rename this device. Try again.")
    expect(callsTo('GET', '/api/devices')).toHaveLength(2)
    expect(names()).toEqual(['Chrome on Windows'])

    // Any other failure says the same.
    answer('PATCH /api/devices/D1', 'network-error')
    await rows()[0]!.get('[data-test=device-name]').trigger('click')
    await wrapper.get('[data-test=device-rename-input]').setValue('Desk')
    await wrapper.get('[data-test=device-rename-input]').trigger('blur')
    await settle()
    expect(notice().text()).toBe(texts.renameDeviceFailed)
    expect(session.phase).toBe('ready')
    expect(wrapper.find('[data-test=device-rename-input]').exists()).toBe(false)
  })

  it('confirms before removing', async () => {
    answer('GET /api/devices', listOf(THIS, PHONE))
    await openDevices()
    await rows()[1]!.get('[data-test=device-remove]').trigger('click')
    expect(wrapper.get('[data-test=device-remove-text]').text()).toBe(
      'Remove "Safari on iPhone"? It will be signed out.',
    )
    expect(wrapper.get('[data-test=device-confirm-remove]').text()).toBe('Remove')
    const cancel = wrapper.get('[data-test=device-cancel-remove]')
    expect(cancel.text()).toBe('Cancel')
    await cancel.trigger('click')
    await settle()
    expect(wrapper.find('[data-test=device-remove-text]').exists()).toBe(false)
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
  })

  it('removes another device', async () => {
    answer('GET /api/devices', listOf(THIS, PHONE), listOf(THIS))
    answer('DELETE /api/devices/D2', { status: 204 })
    await openDevices()
    await rows()[1]!.get('[data-test=device-remove]').trigger('click')
    await wrapper.get('[data-test=device-confirm-remove]').trigger('click')
    await settle()
    expect(callsTo('DELETE', '/api/devices/D2')).toHaveLength(1)
    expect(callsTo('GET', '/api/devices')).toHaveLength(2)
    expect(names()).toEqual(['Chrome on Windows'])
    expect(notice().exists()).toBe(false)
    expect(session.signedIn).toBe(true)
  })

  it('already signed out', async () => {
    answer('GET /api/devices', listOf(THIS, PHONE), listOf(THIS))
    answer('DELETE /api/devices/D2', error(404, 'DEVICE_GONE', 'That device is already signed out.'))
    await openDevices()
    await rows()[1]!.get('[data-test=device-remove]').trigger('click')
    await wrapper.get('[data-test=device-confirm-remove]').trigger('click')
    await settle()
    expect(notice().text()).toBe('"Safari on iPhone" is already signed out.')
    expect(callsTo('GET', '/api/devices')).toHaveLength(2)
    expect(names()).toEqual(['Chrome on Windows'])
  })

  it('remove fails', async () => {
    answer('GET /api/devices', listOf(THIS, PHONE))
    answer('DELETE /api/devices/D2', 'network-error')
    await openDevices()
    await rows()[1]!.get('[data-test=device-remove]').trigger('click')
    await wrapper.get('[data-test=device-confirm-remove]').trigger('click')
    await settle()
    expect(notice().text()).toBe('Couldn\'t remove "Safari on iPhone". Try again.')
    expect(session.phase).toBe('ready')
    expect(names()).toEqual(['Chrome on Windows', 'Safari on iPhone'])
    // It can be removed again.
    await rows()[1]!.get('[data-test=device-remove]').trigger('click')
    expect(wrapper.get('[data-test=device-confirm-remove]').attributes('disabled')).toBeUndefined()
  })

  it('removing this device signs out', async () => {
    answer('GET /api/devices', listOf(THIS, PHONE))
    answer('DELETE /api/devices/D1', { status: 204 })
    await openDevices()
    await rows()[0]!.get('[data-test=device-remove]').trigger('click')
    expect(wrapper.get('[data-test=device-remove-text]').text()).toBe(
      'Remove "Chrome on Windows"? It will be signed out.',
    )
    answer('GET /api/auth/state', state(true, false))
    await wrapper.get('[data-test=device-confirm-remove]').trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/login')
    expect(session.signedIn).toBe(false)
    expect(wrapper.find('[data-test=signed-out]').exists()).toBe(false)
    expect(ui.dialog).toBe('none')
    expect(calls.at(-1)).toMatchObject({ method: 'DELETE', path: '/api/devices/D1' })
    expect(callsTo('POST', '/api/auth/logout')).toHaveLength(0)
  })
})

describe('fingerprint unlock in This device', () => {
  const OPTIONS = { status: 200, body: { publicKey: REGISTER_OPTIONS } }
  const setUp = () => wrapper.find('[data-test=device-set-up]')

  it('sets up with the password', async () => {
    answer('GET /api/devices', listOf(THIS, PHONE), listOf({ ...THIS, passkey: true }, PHONE))
    answer(
      'POST /api/passkey/register/options',
      error(401, 'WRONG_PASSWORD', 'Wrong password. 4 attempts left.'),
      OPTIONS,
    )
    answer('POST /api/passkey/register', { status: 204 })
    // Within the minute after signing in too: this asks for the password all the same.
    await openThisDevice({ passkeySetupFree: true })
    expect(wrapper.get('[data-test=this-device-fingerprint] h4').text()).toBe('Fingerprint unlock')
    expect(setUp().text()).toBe('Set up fingerprint')

    await setUp().trigger('click')
    await settle()
    expect(callsTo('POST', '/api/passkey/register/options')).toHaveLength(0)
    expect(wrapper.get('[data-test=device-passkey-title]').text()).toBe(
      'Enter your password to set up fingerprint unlock',
    )
    const input = wrapper.get('[data-test=device-passkey-password]')
    expect(input.attributes('type')).toBe('password')
    expect(input.attributes('autocomplete')).toBe('off')
    expect(document.activeElement).toBe(input.element)
    expect(wrapper.get('label[for=device-passkey-password]').text()).toBe('Password')

    // A wrong password: the core's words, the field emptied, nothing set up.
    await input.setValue('not it')
    await wrapper.get('[data-test=device-passkey-form]').trigger('submit')
    await settle()
    expect(wrapper.get('[data-test=device-passkey-error]').text()).toBe(
      'Wrong password. 4 attempts left.',
    )
    expect((input.element as HTMLInputElement).value).toBe('')
    expect(credentials.create).not.toHaveBeenCalled()

    await input.setValue('the password')
    await wrapper.get('[data-test=device-passkey-form]').trigger('submit')
    await settle()
    const options = callsTo('POST', '/api/passkey/register/options')
    expect(JSON.parse(options.at(-1)!.body!)).toEqual({ password: 'the password' })
    expect(credentials.create).toHaveBeenCalledTimes(1)
    expect(JSON.parse(callsTo('POST', '/api/passkey/register')[0]!.body!)).toEqual({
      credential: CREATED_JSON,
    })
    // The auth state and the list read again.
    const order = calls.map((c) => `${c.method} ${c.path}`)
    const saved = order.indexOf('POST /api/passkey/register')
    expect(order.lastIndexOf('GET /api/auth/state')).toBeGreaterThan(saved)
    expect(order.lastIndexOf('GET /api/devices')).toBeGreaterThan(saved)
    expect(wrapper.find('[data-test=device-passkey-form]').exists()).toBe(false)
    expect(wrapper.get('[data-test=fingerprint-on]').text()).toBe('Fingerprint on')
    expect(setUp().exists()).toBe(false)
    await go('devices')
    expect(rows()[0]!.get('[data-test=device-passkey]').text()).toBe('Fingerprint on')
  })

  it('a cancelled setup says so', async () => {
    answer('GET /api/devices', listOf(THIS))
    answer('POST /api/passkey/register/options', OPTIONS)
    createAnswers({ reject: cancelled() })
    await openThisDevice()
    await setUp().trigger('click')
    await settle()
    await wrapper.get('[data-test=device-passkey-password]').setValue('pw')
    await wrapper.get('[data-test=device-passkey-form]').trigger('submit')
    await settle()
    expect(wrapper.get('[data-test=device-passkey-error]').text()).toBe(
      "Couldn't set up fingerprint unlock. Try again.",
    )
    expect(callsTo('POST', '/api/passkey/register')).toHaveLength(0)
    expect(wrapper.get('[data-test=device-passkey-submit]').attributes('disabled')).toBeUndefined()
  })

  it("explains why it can't", async () => {
    const why = {
      needs_https: 'Fingerprint unlock needs an HTTPS address.',
      use_localhost: texts.passkeyUseLocalhost(location.port),
      needs_hostname: 'Fingerprint unlock needs a web address with a name, not an IP address.',
    } as const
    for (const [passkeyAvailable, text] of Object.entries(why)) {
      answer('GET /api/devices', listOf(THIS, PHONE))
      await openThisDevice({ passkeyAvailable: passkeyAvailable as keyof typeof why })
      expect(setUp().exists()).toBe(false)
      expect(wrapper.findAll('[data-test=device-passkey-why]')).toHaveLength(1)
      expect(wrapper.get('[data-test=device-passkey-why]').text()).toBe(text)
      wrapper.unmount()
    }
    expect(texts.passkeyUseLocalhost('7801')).toBe(
      'Fingerprint unlock works at http://localhost:7801. Open the Hub there to set it up.',
    )
  })

  it('shows setup without asking the browser', async () => {
    const available = vi.fn(async () => false)
    vi.stubGlobal('PublicKeyCredential', { isUserVerifyingPlatformAuthenticatorAvailable: available })
    answer('GET /api/devices', listOf(THIS))
    await openThisDevice()
    expect(lockState.device?.passkeyAvailable).toBe('yes')
    expect(setUp().text()).toBe('Set up fingerprint')
    expect(available).not.toHaveBeenCalled()
    expect(credentials.create).not.toHaveBeenCalled()
    expect(credentials.get).not.toHaveBeenCalled()
  })
})

describe('notifications', () => {
  type Sub = { endpoint: string; toJSON(): object; unsubscribe: ReturnType<typeof vi.fn> }
  /** The browser's stand-in: its permission, its subscription and the question's answer. */
  const browser = {
    permission: 'default' as NotificationPermission,
    answer: 'granted' as NotificationPermission | Promise<NotificationPermission>,
    sub: null as Sub | null,
    requestPermission: vi.fn(),
  }

  const subscription = (): Sub => {
    const sub: Sub = {
      endpoint: 'https://push.example/this',
      toJSON: () => ({ endpoint: sub.endpoint, keys: { p256dh: 'P', auth: 'A' } }),
      unsubscribe: vi.fn(async () => {
        if (browser.sub === sub) browser.sub = null
        return true
      }),
    }
    return sub
  }

  /** A browser at an HTTPS address that can have notifications; `over` changes its state. */
  function canNotify(over: Partial<Omit<typeof browser, 'requestPermission'>> = {}) {
    browser.permission = 'default'
    browser.answer = 'granted'
    browser.sub = null
    Object.assign(browser, over)
    browser.requestPermission = vi.fn(async () => {
      browser.permission = await browser.answer
      return browser.permission
    })
    vi.stubGlobal('isSecureContext', true)
    vi.stubGlobal('PushManager', class {})
    vi.stubGlobal('Notification', {
      get permission() {
        return browser.permission
      },
      requestPermission: (...args: unknown[]) => browser.requestPermission(...args),
    })
    Object.defineProperty(navigator, 'serviceWorker', { value: {}, configurable: true })
    fake.reg = {
      pushManager: {
        getSubscription: async () => browser.sub,
        subscribe: async () => (browser.sub = subscription()),
      },
    }
    answer('GET /api/push/key', { status: 200, body: { publicKey: 'BPx2kq4nBk3n8Zl0dQ' } })
    answer('PUT /api/push/subscription', { status: 204 })
    answer('DELETE /api/push/subscription', { status: 204 })
  }

  const mine = () => wrapper.get('[data-test=this-device-notifications]')
  const stateOf = (row = rows()[0]!) => row.get('[data-test=device-notifications]').text()
  /** What this device's row in Devices says; This device is shown again after. */
  async function stateInDevices() {
    await go('devices')
    const text = stateOf()
    await go('thisDevice')
    return text
  }
  const turnOnButton = () => mine().find('[data-test=notifications-turn-on]')
  const turnOffButton = () => mine().find('[data-test=notifications-turn-off]')
  const why = () => mine().find('[data-test=notifications-why]')
  const stopped = () => mine().find('[data-test=notifications-stopped]')
  const failure = () => mine().find('[data-test=notifications-error]')

  it('shows notifications on other devices', async () => {
    answer(
      'GET /api/devices',
      listOf(THIS, { ...PHONE, notifications: true }, { ...OLD, id: 'D4', notifications: false }, OLD),
    )
    await openDevices()
    const [, phone, off, old] = rows()
    expect(stateOf(phone)).toBe('Notifications on')
    expect(stateOf(off)).toBe('Notifications off')
    // An older core says nothing: off.
    expect(stateOf(old)).toBe('Notifications off')
    // After Fingerprint on/off, in the same line.
    const line = phone!.get('[data-test=device-passkey]').element.parentElement!
    expect(line.textContent!.replace(/\s+/g, ' ').trim()).toBe(
      'Locked·Last used 5m ago·Fingerprint on·Notifications on',
    )
    // Neither a switch nor the setup, on this device's row either: those are in This device.
    for (const control of ['device-notifications-area', 'device-set-up', 'device-passkey-why']) {
      expect(wrapper.find(`[data-test=${control}]`).exists()).toBe(false)
    }
  })

  it('this device: off', async () => {
    canNotify()
    answer('GET /api/devices', listOf({ ...THIS, notifications: false }))
    await openThisDevice()
    await go('devices')
    const line = rows()[0]!.get('[data-test=device-passkey]').element.parentElement!
    expect(line.textContent!.replace(/\s+/g, ' ').trim()).toBe(
      'In use·Last used just now·Fingerprint off·Notifications off',
    )
    await go('thisDevice')
    expect(turnOnButton().text()).toBe('Turn on notifications')
    expect(turnOnButton().attributes('disabled')).toBeUndefined()
    expect(turnOffButton().exists()).toBe(false)
    expect(why().exists()).toBe(false)
  })

  it('this device: on', async () => {
    canNotify({ permission: 'granted', sub: subscription() })
    answer('GET /api/devices', listOf({ ...THIS, notifications: true }))
    await openThisDevice()
    expect(await stateInDevices()).toBe('Notifications on')
    expect(turnOffButton().text()).toBe('Turn off')
    expect(turnOnButton().exists()).toBe(false)
  })

  it('this device: busy', async () => {
    let answerQuestion!: (p: NotificationPermission) => void
    canNotify({ answer: new Promise((resolve) => (answerQuestion = resolve)) })
    answer('GET /api/devices', listOf({ ...THIS, notifications: false }))
    await openThisDevice()
    await turnOnButton().trigger('click')
    await settle()
    expect(await stateInDevices()).toBe('Notifications off')
    expect(turnOnButton().text()).toBe('Turning on…')
    expect(turnOnButton().attributes('disabled')).toBeDefined()
    answer('GET /api/devices', listOf({ ...THIS, notifications: true }))
    answerQuestion('granted')
    await settle()
    expect(await stateInDevices()).toBe('Notifications on')

    const del = later()
    answer('DELETE /api/push/subscription', del.reply)
    await turnOffButton().trigger('click')
    await settle()
    expect(await stateInDevices()).toBe('Notifications on')
    expect(turnOffButton().text()).toBe('Turn off')
    expect(turnOffButton().attributes('disabled')).toBeDefined()
    del.give({ status: 204 })
    await settle()
  })

  it("this device: why it can't", async () => {
    const IPHONE =
      'Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Mobile/15E148 Safari/604.1'
    const cases: [() => void, string][] = [
      [() => (fake.reg = null), "This browser can't show notifications."],
      [() => vi.stubGlobal('isSecureContext', false), 'Notifications need an HTTPS address.'],
      [
        () => Object.defineProperty(navigator, 'userAgent', { value: IPHONE, configurable: true }),
        'On iPhone, tap Share → Add to Home Screen, then open Alweice Hub from your Home Screen to turn on notifications.',
      ],
      [
        () => (browser.permission = 'denied'),
        "Notifications are blocked for this site. Allow them in your browser's site settings, then try again.",
      ],
    ]
    for (const [setUp, text] of cases) {
      canNotify()
      setUp()
      answer('GET /api/devices', listOf({ ...THIS, notifications: false }))
      await openThisDevice()
      expect(await stateInDevices()).toBe('Notifications off')
      expect(why().text()).toBe(text)
      expect(turnOnButton().exists()).toBe(false)
      expect(turnOffButton().exists()).toBe(false)
      wrapper.unmount()
      delete (navigator as unknown as Record<string, unknown>).userAgent
    }
    // jsdom itself is not a secure context: that is what every other test of the list shows.
    expect(calls.filter((c) => c.path.startsWith('/api/push/'))).toEqual([])
  })

  it('this device: stopped', async () => {
    localStorage.setItem(STORAGE_KEY, 'on')
    canNotify({ permission: 'granted' })
    answer('GET /api/devices', listOf({ ...THIS, notifications: false }))
    await openThisDevice()
    expect(await stateInDevices()).toBe('Notifications off')
    expect(stopped().text()).toBe('Notifications stopped on this device.')
    expect(turnOnButton().text()).toBe('Turn on notifications')
  })

  it('this device: stopped and blocked', async () => {
    localStorage.setItem(STORAGE_KEY, 'on')
    canNotify({ permission: 'denied' })
    answer('GET /api/devices', listOf({ ...THIS, notifications: false }))
    await openThisDevice()
    expect(await stateInDevices()).toBe('Notifications off')
    expect(stopped().text()).toBe(
      "Notifications stopped on this device. Notifications are blocked for this site. Allow them in your browser's site settings, then try again.",
    )
    expect(turnOnButton().exists()).toBe(false)
  })

  it('this device: turning on failed', async () => {
    canNotify()
    answer('GET /api/devices', listOf({ ...THIS, notifications: false }))
    answer(
      'PUT /api/push/subscription',
      error(424, 'PUSH_SEND_FAILED', "Couldn't reach the push service."),
      { status: 204 },
    )
    await openThisDevice()
    await turnOnButton().trigger('click')
    await settle()
    expect(failure().text()).toBe(
      "Couldn't turn on notifications: can't reach the push service. Try again.",
    )
    expect(failure().attributes('role')).toBe('alert')
    expect(turnOnButton().attributes('disabled')).toBeUndefined()
    // The list is not read again after a failure.
    expect(callsTo('GET', '/api/devices')).toHaveLength(1)
    await turnOnButton().trigger('click')
    await settle()
    expect(failure().exists()).toBe(false)
    expect(callsTo('PUT', '/api/push/subscription')).toHaveLength(2)
  })

  it('this device: turning off failed', async () => {
    canNotify({ permission: 'granted', sub: subscription() })
    answer('GET /api/devices', listOf({ ...THIS, notifications: true }))
    answer('DELETE /api/push/subscription', 'network-error')
    await openThisDevice()
    await turnOffButton().trigger('click')
    await settle()
    expect(failure().text()).toBe("Couldn't turn off notifications. Try again.")
    expect(turnOffButton().attributes('disabled')).toBeUndefined()
    expect(await stateInDevices()).toBe('Notifications on')
  })

  it('refreshes with what the core says', async () => {
    // The browser has a subscription; whether it is on is the core's word.
    canNotify({ permission: 'granted', sub: subscription() })
    answer('GET /api/devices', listOf({ ...THIS, notifications: true }))
    await openThisDevice()
    expect(await stateInDevices()).toBe('Notifications on')
    wrapper.unmount()

    canNotify({ permission: 'granted', sub: subscription() })
    answer('GET /api/devices', listOf({ ...THIS, notifications: false }))
    await openThisDevice()
    expect(await stateInDevices()).toBe('Notifications off')
    wrapper.unmount()

    // An older core: off.
    canNotify({ permission: 'granted', sub: subscription() })
    answer('GET /api/devices', listOf(THIS))
    await openThisDevice()
    expect(await stateInDevices()).toBe('Notifications off')
  })

  it('reloads the list after switching', async () => {
    canNotify()
    answer('GET /api/devices', listOf({ ...THIS, notifications: false }))
    await openThisDevice()
    const reads = () => callsTo('GET', '/api/devices').length
    let before = reads()
    answer('GET /api/devices', listOf({ ...THIS, notifications: true }))
    await turnOnButton().trigger('click')
    await settle()
    expect(reads()).toBe(before + 1)
    expect(turnOffButton().exists()).toBe(true)
    expect(await stateInDevices()).toBe('Notifications on')
    before = reads()
    answer('GET /api/devices', listOf({ ...THIS, notifications: false }))
    await turnOffButton().trigger('click')
    await settle()
    expect(reads()).toBe(before + 1)
    expect(turnOnButton().exists()).toBe(true)
    expect(await stateInDevices()).toBe('Notifications off')
  })

  it('signing out while locked forgets the switch', async () => {
    canNotify()
    answer('GET /api/devices', listOf({ ...THIS, notifications: false }))
    answer('PUT /api/push/subscription', 'network-error')
    await openThisDevice()
    await turnOnButton().trigger('click')
    await settle()
    expect(notificationState.error).not.toBeNull()
    // Locked, then signed out from the lock screen.
    lockState.locked = true
    await settle()
    session.signedIn = false
    await settle()
    expect(notificationState).toEqual({ status: 'off', busy: null, error: null })
  })

  it('never asks on its own', async () => {
    canNotify()
    const noPasskey = { device: { ...DEVICE, passkeyAvailable: 'use_localhost' as const } }
    answer('GET /api/auth/state', state(true, false), state(true, true, API_VERSION, noPasskey))
    answer('POST /api/auth/login', { status: 204 })
    answer('GET /api/devices', listOf({ ...THIS, notifications: false }))
    await open('/login')
    await signIn('the password')
    expect(router.currentRoute.value.path).toBe('/')
    await openSection('thisDevice')
    expect(turnOnButton().exists()).toBe(true)
    expect(await stateInDevices()).toBe('Notifications off')
    expect(browser.requestPermission).not.toHaveBeenCalled()
  })
})
