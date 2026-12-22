// The html viewer (PRD-37 C10): the sandboxed frame and its address, the renewals while it is
// mounted, a new address once the old one is gone, loading again when the file changed or the
// page comes back from the background, and a first address that cannot be had.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import HtmlViewer, { RENEW_MS } from '../src/components/files/HtmlViewer.vue'
import TextViewer from '../src/components/files/TextViewer.vue'
import { resetFileTabs } from '../src/files/fileTabs'
import { resetTextPrefs } from '../src/files/textPrefs'
import { viewerFor } from '../src/files/viewers'
import '../src/files/registerViewers'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { box, serve, serveEdit } from './file-tab-helpers'
import { answer, calls, error, later, open, sessionOf, settle, state, useFakeCore, wrapper } from './harness'

useFakeCore()

const T1 = 'a'.repeat(32)
const T2 = 'b'.repeat(32)
const U1 = `/files-view/${T1}/w/r/index.html`
const U2 = `/files-view/${T2}/w/r/index.html`
const issued = (token: string, url: string) => ({
  status: 200,
  body: { token, url, expiresIn: 120 },
})
const GONE = error(404, 'VIEW_TOKEN_GONE', 'This preview has expired.')
const RENEWED = { status: 204 }

const posts = (path: string) => calls.filter((c) => c.method === 'POST' && c.path === path)
const issues = () => posts('/api/files/view-token')
const renewals = () => posts('/api/files/view-token/renew')
const bodyOf = (c: { body?: string }) => JSON.parse(c.body ?? 'null') as unknown

const mounted: VueWrapper[] = []

function mountViewer(machine = 'local', path = '/w/r/index.html') {
  const w = mount(HtmlViewer, {
    props: { machine, path, version: 0 },
    attachTo: document.body,
  })
  mounted.push(w)
  return w
}

const frame = (w: VueWrapper) => w.get('[data-test=html-frame]')
const step = (ms: number) => vi.advanceTimersByTimeAsync(ms)

function setVisibility(value: 'visible' | 'hidden') {
  Object.defineProperty(document, 'visibilityState', { value, configurable: true })
  document.dispatchEvent(new Event('visibilitychange'))
}

beforeEach(() => {
  machinesState.list = []
})

afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
  vi.useRealTimers()
  Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true })
})

describe('the html viewer', () => {
  it('asks for an address once and shows the page in a sandboxed frame (V1)', async () => {
    const reply = later()
    answer('POST /api/files/view-token', reply.reply)
    answer('POST /api/files/view-token/renew', RENEWED)
    const w = mountViewer()
    await flushPromises()
    expect(w.find('[data-test=html-frame]').exists()).toBe(false)
    expect(w.get('[data-test=html-loading]').text()).toBe('Loading…')
    expect(issues()).toHaveLength(1)
    expect(bodyOf(issues()[0]!)).toEqual({ machine: 'local', path: '/w/r/index.html' })

    reply.give(issued(T1, U1))
    await flushPromises()
    const el = frame(w).element
    expect(el.getAttribute('src')).toBe(U1)
    expect(el.getAttribute('sandbox')).toBe('allow-scripts allow-popups allow-popups-to-escape-sandbox')
    expect(el.getAttribute('title')).toBe('index.html')
    expect(w.find('[data-test=html-loading]').exists()).toBe(false)
    expect(issues()).toHaveLength(1)
  })

  it('asks this computer for the address of a file on another machine (V2)', async () => {
    machinesState.list = [box()]
    answer('POST /api/files/view-token', issued(T1, U1))
    answer('POST /api/files/view-token/renew', RENEWED)
    const w = mountViewer('m1')
    await flushPromises()
    expect(frame(w).attributes('src')).toBe(U1)
    expect(issues()).toHaveLength(1)
    expect(bodyOf(issues()[0]!)).toEqual({ machine: 'm1', path: '/w/r/index.html' })
    expect(calls.some((c) => c.path.startsWith('/api/machines/'))).toBe(false)
  })

  it('renews the address every minute without loading the page again (V3)', async () => {
    vi.useFakeTimers()
    answer('POST /api/files/view-token', issued(T1, U1))
    answer('POST /api/files/view-token/renew', RENEWED)
    const w = mountViewer()
    await step(0)
    const el = frame(w).element
    expect(el.getAttribute('data-load')).toBe('1')

    await step(RENEW_MS - 1000)
    expect(renewals()).toHaveLength(0)
    await step(1000)
    expect(renewals()).toHaveLength(1)
    expect(bodyOf(renewals()[0]!)).toEqual({ token: T1 })
    await step(RENEW_MS)
    expect(renewals()).toHaveLength(2)
    expect(bodyOf(renewals()[1]!)).toEqual({ token: T1 })
    expect(frame(w).element).toBe(el)
    expect(frame(w).attributes('data-load')).toBe('1')
  })

  it('an address gone gets a new one and loads the page from it (V4)', async () => {
    vi.useFakeTimers()
    answer('POST /api/files/view-token', issued(T1, U1), issued(T2, U2))
    answer('POST /api/files/view-token/renew', GONE, RENEWED)
    const w = mountViewer()
    await step(0)
    const el = frame(w).element

    await step(RENEW_MS)
    expect(renewals()).toHaveLength(1)
    expect(issues()).toHaveLength(2)
    expect(frame(w).element).not.toBe(el)
    expect(frame(w).attributes('src')).toBe(U2)
    expect(frame(w).attributes('data-load')).toBe('2')

    await step(RENEW_MS)
    expect(renewals()).toHaveLength(2)
    expect(bodyOf(renewals()[1]!)).toEqual({ token: T2 })
  })

  it('any other failed renewal changes nothing and the next one comes a minute later (V5)', async () => {
    vi.useFakeTimers()
    answer('POST /api/files/view-token', issued(T1, U1))
    answer('POST /api/files/view-token/renew', error(500, 'INTERNAL', 'x'), RENEWED)
    const w = mountViewer()
    await step(0)
    const el = frame(w).element

    await step(RENEW_MS)
    expect(renewals()).toHaveLength(1)
    expect(issues()).toHaveLength(1)
    expect(frame(w).element).toBe(el)
    expect(frame(w).attributes('src')).toBe(U1)
    expect(w.find('[data-test=viewer-error]').exists()).toBe(false)

    await step(RENEW_MS)
    expect(renewals()).toHaveLength(2)
    expect(bodyOf(renewals()[1]!)).toEqual({ token: T1 })
  })

  it('a new address that cannot be had keeps the page and tries again a minute later (V13)', async () => {
    vi.useFakeTimers()
    answer(
      'POST /api/files/view-token',
      issued(T1, U1),
      error(503, 'MACHINE_OFFLINE', 'x'),
      issued(T2, U2),
    )
    answer('POST /api/files/view-token/renew', GONE)
    const w = mountViewer()
    await step(0)
    const el = frame(w).element

    await step(RENEW_MS)
    expect(renewals()).toHaveLength(1)
    expect(issues()).toHaveLength(2)
    expect(frame(w).element).toBe(el)
    expect(frame(w).attributes('src')).toBe(U1)
    expect(w.find('[data-test=viewer-error]').exists()).toBe(false)

    await step(RENEW_MS)
    expect(renewals()).toHaveLength(2)
    expect(bodyOf(renewals()[1]!)).toEqual({ token: T1 })
    expect(issues()).toHaveLength(3)
    expect(frame(w).element).not.toBe(el)
    expect(frame(w).attributes('src')).toBe(U2)
  })

  describe('a new version of the file (V6)', () => {
    it('renews, then loads the same address in a new frame', async () => {
      vi.useFakeTimers()
      answer('POST /api/files/view-token', issued(T1, U1))
      answer('POST /api/files/view-token/renew', RENEWED)
      const w = mountViewer()
      await step(0)
      const el = frame(w).element

      await w.setProps({ version: 1 })
      await step(0)
      expect(renewals()).toHaveLength(1)
      expect(bodyOf(renewals()[0]!)).toEqual({ token: T1 })
      expect(issues()).toHaveLength(1)
      expect(frame(w).element).not.toBe(el)
      expect(frame(w).attributes('data-load')).toBe('2')
      expect(frame(w).attributes('src')).toBe(U1)
    })

    it('an address gone gets a new one, loaded once', async () => {
      vi.useFakeTimers()
      answer('POST /api/files/view-token', issued(T1, U1), issued(T2, U2))
      answer('POST /api/files/view-token/renew', GONE)
      const w = mountViewer()
      await step(0)
      const el = frame(w).element

      await w.setProps({ version: 1 })
      await step(0)
      expect(renewals()).toHaveLength(1)
      expect(issues()).toHaveLength(2)
      expect(frame(w).element).not.toBe(el)
      expect(frame(w).attributes('src')).toBe(U2)
      expect(frame(w).attributes('data-load')).toBe('2')
    })
  })

  describe('coming back from the background (V7)', () => {
    it('renews at once and keeps the frame', async () => {
      vi.useFakeTimers()
      answer('POST /api/files/view-token', issued(T1, U1))
      answer('POST /api/files/view-token/renew', RENEWED)
      const w = mountViewer()
      await step(0)
      const el = frame(w).element

      setVisibility('hidden')
      await step(0)
      expect(renewals()).toHaveLength(0)
      setVisibility('visible')
      await step(0)
      expect(renewals()).toHaveLength(1)
      expect(frame(w).element).toBe(el)
      expect(frame(w).attributes('data-load')).toBe('1')
    })

    it('an address gone gets a new one', async () => {
      vi.useFakeTimers()
      answer('POST /api/files/view-token', issued(T1, U1), issued(T2, U2))
      answer('POST /api/files/view-token/renew', GONE)
      const w = mountViewer()
      await step(0)
      const el = frame(w).element

      setVisibility('hidden')
      await step(0)
      setVisibility('visible')
      await step(0)
      expect(renewals()).toHaveLength(1)
      expect(issues()).toHaveLength(2)
      expect(frame(w).element).not.toBe(el)
      expect(frame(w).attributes('src')).toBe(U2)
    })
  })

  describe('unmounted (V8)', () => {
    it('renews no more', async () => {
      vi.useFakeTimers()
      answer('POST /api/files/view-token', issued(T1, U1))
      answer('POST /api/files/view-token/renew', RENEWED)
      const w = mountViewer()
      await step(0)
      w.unmount()
      mounted.splice(0)
      setVisibility('visible')
      await step(3 * RENEW_MS)
      expect(renewals()).toHaveLength(0)
    })

    it('an address arriving after it shows nothing and starts no renewals', async () => {
      vi.useFakeTimers()
      const reply = later()
      answer('POST /api/files/view-token', reply.reply)
      answer('POST /api/files/view-token/renew', RENEWED)
      const w = mountViewer()
      await step(0)
      w.unmount()
      mounted.splice(0)
      reply.give(issued(T1, U1))
      await step(0)
      expect(document.querySelector('[data-test=html-frame]')).toBeNull()
      await step(3 * RENEW_MS)
      expect(renewals()).toHaveLength(0)
    })
  })

  it('a first address that cannot be had says so and can be tried again (V9)', async () => {
    answer(
      'POST /api/files/view-token',
      error(503, 'MACHINE_OFFLINE', 'x'),
      issued(T1, U1),
    )
    answer('POST /api/files/view-token/renew', RENEWED)
    const w = mountViewer()
    await flushPromises()
    expect(w.find('[data-test=html-frame]').exists()).toBe(false)
    expect(w.find('[data-test=html-loading]').exists()).toBe(false)
    expect(w.get('[data-test=viewer-error]').text()).toBe('Cannot read this file.')
    expect(w.get('[data-test=viewer-retry]').text()).toBe('Retry')
    expect(session.phase).not.toBe('unreachable')

    await w.get('[data-test=viewer-retry]').trigger('click')
    await flushPromises()
    expect(issues()).toHaveLength(2)
    expect(frame(w).attributes('src')).toBe(U1)
    expect(w.find('[data-test=viewer-error]').exists()).toBe(false)
    expect(session.phase).not.toBe('unreachable')
  })

  it('a retry that works renews every minute, once (V9)', async () => {
    vi.useFakeTimers()
    answer(
      'POST /api/files/view-token',
      error(503, 'MACHINE_OFFLINE', 'x'),
      issued(T1, U1),
    )
    answer('POST /api/files/view-token/renew', RENEWED)
    const w = mountViewer()
    await step(0)
    await step(RENEW_MS)
    expect(renewals()).toHaveLength(0)
    await w.get('[data-test=viewer-retry]').trigger('click')
    await step(0)
    expect(frame(w).attributes('src')).toBe(U1)
    await step(RENEW_MS)
    expect(renewals()).toHaveLength(1)
  })
})

describe('registered for html files (V10)', () => {
  beforeEach(() => {
    resetFileTabs()
    resetTextPrefs()
  })

  it('is the viewer of html', () => {
    expect(viewerFor('html')).toBe(HtmlViewer)
    expect(viewerFor('text')).toBe(TextViewer)
  })

  it('shows an html file opened in its tab', async () => {
    const path = '/w/r/index.html'
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', { status: 200, body: { sessions: [sessionOf('S1')], seq: 0, run: 'R' } })
    answer('GET /api/sessions/S1/items', 'pending')
    answer('POST /api/files/link/resolve', { status: 200, body: { machine: 'local', path } })
    answer('POST /api/files/link', { status: 200, body: { code: 'c1' } })
    serve(path, '<!doctype html><p>hi</p>')
    serveEdit(path, '<!doctype html><p>hi</p>')
    answer(`PUT /api/files/view-text?token=${T1}`, { status: 204 })
    answer('POST /api/files/view-token', issued(T1, U1))
    answer('POST /api/files/view-token/renew', RENEWED)
    await open('/files/c1')
    await settle()
    expect(wrapper.find('[data-test=html-viewer]').exists()).toBe(true)
    expect(wrapper.find('[data-test=text-viewer]').exists()).toBe(false)
    expect(wrapper.get('[data-test=html-frame]').attributes('src')).toBe(U1)
  })
})
