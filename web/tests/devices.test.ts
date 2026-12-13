// The device list (PRD-27): the sidebar's Devices button, listing, renaming, removing and setting
// up fingerprint unlock. The browser's passkeys are tests/credentials.ts' stand-in.
import { describe, expect, it, vi } from 'vitest'
import type { Device, DeviceInfo } from '../src/api'
import { lockState } from '../src/lock'
import { session } from '../src/session'
import { texts } from '../src/texts'
import { ui } from '../src/ui'
import { CREATED_JSON, cancelled, createAnswers, credentials, REGISTER_OPTIONS, useFakeCredentials } from './credentials'
import {
  answer,
  calls,
  DEVICE,
  error,
  later,
  open,
  router,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()
useFakeCredentials()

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

/** Signed in on `/` on `device` (the auth state's), the device list open. */
async function openDevices(device: Partial<DeviceInfo> = {}) {
  answer('GET /api/auth/state', state(true, true, 1, { device: { ...DEVICE, ...device } }))
  await open('/')
  await wrapper.get('[data-test=devices]').trigger('click')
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
    const button = wrapper.get('[data-test=devices]')
    expect(button.attributes('aria-label')).toBe('Devices')
    expect(button.attributes('data-tip')).toBe('Devices')
    // In the footer's row, after Agent settings.
    const footer = button.element.parentElement!
    const order = [...footer.querySelectorAll('button')].map((b) => b.dataset.test)
    expect(order.indexOf('devices')).toBe(order.indexOf('agent-settings') + 1)
    expect(callsTo('GET', '/api/devices')).toHaveLength(0)

    await button.trigger('click')
    await settle()
    expect(ui.dialog).toBe('devices')
    expect(title()).toBe('Devices')
    expect(callsTo('GET', '/api/devices')).toHaveLength(1)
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

describe('fingerprint unlock from the list', () => {
  const OPTIONS = { status: 200, body: { publicKey: REGISTER_OPTIONS } }
  const setUp = () => wrapper.find('[data-test=device-set-up]')

  it('sets up from the list with the password', async () => {
    answer('GET /api/devices', listOf(THIS, PHONE), listOf({ ...THIS, passkey: true }, PHONE))
    answer(
      'POST /api/passkey/register/options',
      error(401, 'WRONG_PASSWORD', 'Wrong password. 4 attempts left.'),
      OPTIONS,
    )
    answer('POST /api/passkey/register', { status: 204 })
    // Within the minute after signing in too: the list asks for the password all the same.
    await openDevices({ passkeySetupFree: true })
    // Only this device's row, and only without a passkey.
    expect(rows()[0]!.find('[data-test=device-set-up]').exists()).toBe(true)
    expect(rows()[1]!.find('[data-test=device-set-up]').exists()).toBe(false)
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
    expect(rows()[0]!.get('[data-test=device-passkey]').text()).toBe('Fingerprint on')
    expect(setUp().exists()).toBe(false)
  })

  it('a cancelled setup from the list says so', async () => {
    answer('GET /api/devices', listOf(THIS))
    answer('POST /api/passkey/register/options', OPTIONS)
    createAnswers({ reject: cancelled() })
    await openDevices()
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
      await openDevices({ passkeyAvailable: passkeyAvailable as keyof typeof why })
      expect(setUp().exists()).toBe(false)
      expect(wrapper.findAll('[data-test=device-passkey-why]')).toHaveLength(1)
      expect(rows()[0]!.get('[data-test=device-passkey-why]').text()).toBe(text)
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
    await openDevices()
    expect(lockState.device?.passkeyAvailable).toBe('yes')
    expect(setUp().text()).toBe('Set up fingerprint')
    expect(available).not.toHaveBeenCalled()
    expect(credentials.create).not.toHaveBeenCalled()
    expect(credentials.get).not.toHaveBeenCalled()
  })
})
