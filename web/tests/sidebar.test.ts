import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createMemoryHistory, type Router } from 'vue-router'
import type { Agent, Session } from '../src/api'
import Sidebar from '../src/components/sidebar/Sidebar.vue'
import NewSessionDialog from '../src/components/NewSessionDialog.vue'
import { agentLogos } from '../src/components/ui/agentLogos'
import { makeRouter } from '../src/router'
import { session } from '../src/session'
import { addSession, sessionsState } from '../src/sessions'
import { useTheme } from '../src/theme'
import { closeDialog, setUiRouter, ui } from '../src/ui'
import { answer, calls, error, sessionOf, useFakeCore } from './harness'

useFakeCore()

const agentOf = (id: string, kind: string, name: string): Agent => ({
  id,
  name,
  kind,
  kindName: kind,
  isDefaultDir: true,
  dirPath: `/h/.${name}`,
  status: 'ok',
  hint: null,
})

const AGENTS = [agentOf('A1', 'claude', 'work'), agentOf('A2', 'other', 'job')]

let w: VueWrapper
let router: Router

beforeEach(() => {
  localStorage.removeItem('alweice-hub-sidebar')
  localStorage.removeItem('alweice-hub-folders')
  localStorage.removeItem('alweice-hub-theme')
  useTheme().value = 'monokai'
  closeDialog()
})

afterEach(() => {
  w?.unmount()
  vi.useRealTimers()
})

async function settle() {
  for (let i = 0; i < 4; i++) {
    await flushPromises()
    await router.isReady()
  }
}

/** The sidebar alone, on `path`, with these sessions and agents on the lists. */
async function mountSidebar(path: string, sessions: Session[] | null, agents: Agent[] = AGENTS) {
  sessionsState.sessions = sessions
  sessionsState.agents = agents
  sessionsState.hasAgents = agents.length > 0
  router = makeRouter(createMemoryHistory())
  await router.push(path)
  setUiRouter(router)
  w = mount(Sidebar, {
    props: { width: 280, 'onUpdate:width': (v: number) => w.setProps({ width: v }) },
    global: { plugins: [router] },
    attachTo: document.body,
  })
  await settle()
}

/** Like reloading the page with the same lists. */
async function remount() {
  const path = router.currentRoute.value.fullPath
  w.unmount()
  await mountSidebar(path, sessionsState.sessions, sessionsState.agents ?? [])
}

const cards = () => w.findAll('[data-test=session]')
const cardIds = () => cards().map((c) => c.attributes('href')!.replace('/sessions/', ''))
const folderNames = () => w.findAll('[data-test=folder-name]').map((n) => n.text())
const byTest = (t: string) => w.get(`[data-test=${t}]`)
const cardOf = (id: string) => cards().find((c) => c.attributes('href') === `/sessions/${id}`)!

describe('sidebar', () => {
  it('sessions are grouped by folder', async () => {
    await mountSidebar('/', [
      sessionOf('01C', { cwd: '/w/other', agentId: 'A2', agentName: 'job', state: 'running' }),
      sessionOf('01B', { cwd: 'D:\\work\\repo', title: '' }),
      sessionOf('01A', { cwd: 'D:\\work\\repo', agentId: 'A9', agentName: 'gone' }),
    ])
    expect(w.get('aside').attributes('aria-label')).toBe('Conversations')
    // Folders by their newest conversation, newest first inside.
    expect(folderNames()).toEqual(['other', 'repo'])
    expect(w.findAll('[data-test=folder-toggle]').map((f) => f.attributes('data-tip'))).toEqual([
      '/w/other',
      'D:\\work\\repo',
    ])
    expect(cardIds()).toEqual(['01C', '01B', '01A'])

    const [other, untitled, gone] = cards()
    // First line: mark, title, time.
    const line = untitled!.findAll(':scope > span')[0]!
    expect(line.find('[role=img]').attributes('aria-label')).toBe('Ended')
    expect(line.get('[data-test=session-title]').text()).toBe('New conversation')
    expect(line.find('[data-test=session-time]').exists()).toBe(true)
    // Second line: the agent's logo (from its kind) and name.
    const second = untitled!.findAll(':scope > span')[1]!
    expect(second.get('path').attributes('fill')).toBe(agentLogos.claude!.color)
    expect(second.get('[data-test=session-agent]').text()).toBe('work')
    // No logo for an unknown kind, or for an agent no longer on the list: the terminal icon.
    expect(other!.find('[data-test=session-agent]').text()).toBe('job')
    expect(other!.findAll(':scope > span')[1]!.find('path[fill]').exists()).toBe(false)
    expect(gone!.findAll(':scope > span')[1]!.find('path[fill]').exists()).toBe(false)

    expect(cards().map((c) => c.attributes('data-state'))).toEqual(['running', 'ended', 'ended'])
    expect(cards().map((c) => c.attributes('data-status'))).toEqual(['idle', 'ended', 'ended'])
  })

  it('cards show four states', async () => {
    await mountSidebar('/sessions/S1', [
      sessionOf('S4', { state: 'running', turnRunning: false }),
      sessionOf('S3', { state: 'running', turnRunning: true }),
      sessionOf('S2', { state: 'waiting', turnRunning: true }),
      sessionOf('S1', { state: 'ended' }),
      sessionOf('S0', { state: 'ended' }),
    ])
    expect(cards().map((c) => c.attributes('data-status'))).toEqual([
      'idle',
      'working',
      'waiting',
      'ended',
      'ended',
    ])
    expect(cards().map((c) => c.get('[role=img]').attributes('aria-label'))).toEqual([
      'Idle',
      'Working',
      'Needs you',
      'Ended',
      'Ended',
    ])
    // Selected: by the address, with both the accent border and the bar on the left.
    expect(cards().map((c) => c.attributes('aria-current') ?? '')).toEqual([
      '',
      '',
      '',
      'page',
      '',
    ])
    const selected = cardOf('S1').classes()
    expect(selected).toContain('border-accent')
    expect(selected).toContain('shadow-[inset_3px_0_0_var(--accent)]')
    expect(cardOf('S2').classes()).toContain('border-waiting-border')
    expect(cardOf('S0').get('[data-test=session-title]').classes()).toContain('text-rail-faint')
    expect(cardOf('S3').get('[data-test=session-title]').classes()).not.toContain('text-rail-faint')

    await router.push('/sessions/S3')
    await settle()
    expect(cardOf('S3').attributes('aria-current')).toBe('page')
    expect(cardOf('S1').attributes('aria-current')).toBeUndefined()
    expect(cardOf('S1').classes()).not.toContain('border-accent')
  })

  it('card times tick every 30 seconds', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval', 'Date'] })
    const now = new Date(2026, 11, 10, 15, 0, 0).getTime()
    vi.setSystemTime(now)
    await mountSidebar('/', [sessionOf('S1', { updatedAt: now / 1000 - 30 })])
    const time = () => w.get('[data-test=session-time]').text()
    expect(time()).toBe('just now')
    vi.advanceTimersByTime(30_000)
    await flushPromises()
    expect(time()).toBe('1m ago')
  })

  it('search matches title, folder and agent', async () => {
    await mountSidebar('/', [
      sessionOf('S4', { cwd: '/w/Repo', title: 'one' }),
      sessionOf('S3', { cwd: '/w/other', title: 'Fix the REPOrt' }),
      sessionOf('S2', { cwd: '/w/other', title: 'two', agentName: 'repoman' }),
      sessionOf('S1', { cwd: '/w/other', title: '' }),
    ])
    const search = byTest('search')
    expect(search.attributes('type')).toBe('search')
    expect(search.attributes('placeholder')).toBe('Search title, folder, agent')
    expect(search.attributes('aria-label')).toBe('Search title, folder, agent')
    expect(w.find('[data-test=clear-search]').exists()).toBe(false)

    await search.setValue('  REPO ')
    expect(cardIds()).toEqual(['S4', 'S3', 'S2'])
    // The title shown counts, also when it is the stand-in for none.
    await search.setValue('new conv')
    expect(cardIds()).toEqual(['S1'])

    const clear = byTest('clear-search')
    expect(clear.attributes('aria-label')).toBe('Clear search')
    await clear.trigger('click')
    expect((search.element as HTMLInputElement).value).toBe('')
    expect(cardIds()).toEqual(['S4', 'S3', 'S2', 'S1'])

    await search.setValue('nothing like it')
    expect(cards()).toHaveLength(0)
    expect(byTest('no-matching').text()).toContain('No matching conversations')
    await byTest('filter-waiting').trigger('click')
    await byTest('reset-filters').trigger('click')
    expect((search.element as HTMLInputElement).value).toBe('')
    expect(byTest('filter-waiting').attributes('aria-pressed')).toBe('false')
    expect(cardIds()).toEqual(['S4', 'S3', 'S2', 'S1'])
    expect(w.find('[data-test=no-matching]').exists()).toBe(false)
  })

  it('filters and next one that needs you', async () => {
    await mountSidebar('/', [
      sessionOf('S6', { cwd: '/b', state: 'waiting' }),
      sessionOf('S5', { cwd: '/a', state: 'running', turnRunning: true }),
      sessionOf('S4', { cwd: '/a', state: 'waiting' }),
      sessionOf('S3', { cwd: '/b', state: 'running' }),
      sessionOf('S2', { cwd: '/a', state: 'waiting' }),
      sessionOf('S1', { cwd: '/b' }),
    ])
    const waiting = byTest('filter-waiting')
    const working = byTest('filter-working')
    expect(waiting.text()).toContain('Needs you')
    expect(waiting.get('[data-test=filter-count]').text()).toBe('3')
    expect(working.text()).toContain('Working')
    expect(working.get('[data-test=filter-count]').text()).toBe('1')

    await waiting.trigger('click')
    expect(waiting.attributes('aria-pressed')).toBe('true')
    expect(cardIds()).toEqual(['S6', 'S4', 'S2'])
    await working.trigger('click')
    expect(waiting.attributes('aria-pressed')).toBe('false')
    expect(working.attributes('aria-pressed')).toBe('true')
    expect(cardIds()).toEqual(['S5'])
    await working.trigger('click')
    expect(working.attributes('aria-pressed')).toBe('false')
    expect(cardIds()).toHaveLength(6)

    // In the order shown: folder /b (S6, S3, S1), then /a (S5, S4, S2).
    const next = byTest('next-waiting')
    expect(next.text()).toBe('Next one that needs you')
    const at = () => router.currentRoute.value.path
    await next.trigger('click')
    await settle()
    expect(at()).toBe('/sessions/S6')
    await next.trigger('click')
    await settle()
    expect(at()).toBe('/sessions/S4')
    await next.trigger('click')
    await settle()
    expect(at()).toBe('/sessions/S2')
    await next.trigger('click')
    await settle()
    expect(at()).toBe('/sessions/S6')
    // From one that does not need you: the next one after it.
    await router.push('/sessions/S3')
    await settle()
    await next.trigger('click')
    await settle()
    expect(at()).toBe('/sessions/S4')
    // Filters and search do not change where it goes.
    await byTest('search').setValue('nothing')
    await next.trigger('click')
    await settle()
    expect(at()).toBe('/sessions/S2')

    sessionsState.sessions = sessionsState.sessions!.map((s) => ({ ...s, state: 'running' }))
    await settle()
    expect(w.find('[data-test=next-waiting]').exists()).toBe(false)
  })

  it('folders stay collapsed and open for the selected one', async () => {
    await mountSidebar('/', [
      sessionOf('S3', { cwd: '/b' }),
      sessionOf('S2', { cwd: '/a', state: 'waiting' }),
      sessionOf('S1', { cwd: '/a' }),
    ])
    const toggles = () => w.findAll('[data-test=folder-toggle]')
    const saved = () => JSON.parse(localStorage.getItem('alweice-hub-folders') ?? 'null')
    expect(toggles().map((t) => t.attributes('aria-expanded'))).toEqual(['true', 'true'])

    await toggles()[1]!.trigger('click')
    expect(toggles()[1]!.attributes('aria-expanded')).toBe('false')
    expect(cardIds()).toEqual(['S3'])
    // Collapsed, it shows how many it holds.
    expect(toggles()[1]!.text()).toContain('2')
    expect(saved()).toEqual(['/a'])

    await remount()
    expect(toggles()[1]!.attributes('aria-expanded')).toBe('false')
    expect(cardIds()).toEqual(['S3'])

    // Opening a conversation in it, by the address: open again.
    await router.push('/sessions/S1')
    await settle()
    expect(toggles()[1]!.attributes('aria-expanded')).toBe('true')
    expect(saved()).toEqual([])
    // Collapsing the selected one's folder works, and stays so.
    await toggles()[1]!.trigger('click')
    await settle()
    expect(toggles()[1]!.attributes('aria-expanded')).toBe('false')

    // "Next one that needs you" into it.
    await router.push('/sessions/S3')
    await settle()
    expect(toggles()[1]!.attributes('aria-expanded')).toBe('false')
    await byTest('next-waiting').trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/sessions/S2')
    expect(toggles()[1]!.attributes('aria-expanded')).toBe('true')

    // A conversation just started or added in a collapsed folder: open once it is shown.
    await toggles()[1]!.trigger('click')
    await router.push('/sessions/S3')
    await settle()
    expect(saved()).toEqual(['/a'])
    addSession(sessionOf('S4', { cwd: '/a' }))
    await router.push('/sessions/S4')
    await settle()
    expect(saved()).toEqual([])

    // An address opened before the list is there: the folder opens once the list arrives.
    // (/a holds the newest now, so it comes first.)
    await toggles()[1]!.trigger('click')
    expect(saved()).toEqual(['/b'])
    const list = sessionsState.sessions
    w.unmount()
    await mountSidebar('/sessions/S3', null)
    expect(saved()).toEqual(['/b'])
    sessionsState.sessions = list
    await settle()
    expect(saved()).toEqual([])

    // A folder whose last conversation is gone is forgotten; when it comes back, it is open.
    await toggles()[1]!.trigger('click')
    expect(saved()).toEqual(['/b'])
    sessionsState.sessions = sessionsState.sessions!.filter((s) => s.cwd !== '/b')
    await settle()
    expect(saved()).toEqual([])
    addSession(sessionOf('S9', { cwd: '/b' }))
    await settle()
    expect(toggles()[0]!.attributes('aria-expanded')).toBe('true')

    // Something broken saved: nothing collapsed.
    localStorage.setItem('alweice-hub-folders', '{"no":1}')
    await remount()
    expect(toggles().map((t) => t.attributes('aria-expanded'))).toEqual(['true', 'true'])
    localStorage.setItem('alweice-hub-folders', '["/a", 3, null]')
    await remount()
    expect(toggles().map((t) => t.attributes('aria-expanded'))).toEqual(['true', 'false'])
  })

  it('delete asks first', async () => {
    await mountSidebar('/sessions/S1', [
      sessionOf('S3', { state: 'running', title: 'Live one', agentName: 'job' }),
      sessionOf('S2', { title: '' }),
      sessionOf('S1'),
    ])
    const del = () => w.findAll('[data-test=delete-session]')
    const dialog = () => document.querySelector('dialog')
    // A sibling of the card's link, not inside it.
    expect(cards()[0]!.find('[data-test=delete-session]').exists()).toBe(false)
    expect(del()[0]!.element.parentElement).toBe(cards()[0]!.element.parentElement)
    expect(del()[0]!.attributes('aria-label')).toBe('Delete “Live one”')
    expect(del()[0]!.attributes('data-tip')).toBe('Delete “Live one”')
    expect(del()[1]!.attributes('aria-label')).toBe('Delete “New conversation”')
    // Hidden only by opacity, so Tab still reaches it.
    expect(del()[0]!.classes()).toContain('opacity-0')
    expect(del()[0]!.classes()).toContain('group-focus-within:opacity-100')
    expect(del()[0]!.classes()).toContain('group-hover:opacity-100')

    // A live one: the address does not change, and Cancel changes nothing.
    await del()[0]!.trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(dialog()!.querySelector('h2')!.textContent).toBe('Delete “Live one”')
    expect(dialog()!.querySelector('[data-test=remove-session-text]')!.textContent).toBe(
      `End and remove "Live one" from Alweice Hub? The agent will be stopped. The conversation stays in job's own history; you can add it back later.`,
    )
    const buttonIn = (text: string) =>
      [...dialog()!.querySelectorAll('button')].find((b) => b.textContent!.trim() === text)!
    buttonIn('Cancel').click()
    await settle()
    expect(dialog()).toBeNull()
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
    expect(cardIds()).toEqual(['S3', 'S2', 'S1'])

    // An ended one, refused: the core's message, the list as it was.
    answer('DELETE /api/sessions/S2', error(409, 'BUSY', 'Try again in a moment.'))
    await del()[1]!.trigger('click')
    await settle()
    expect(dialog()!.querySelector('[data-test=remove-session-text]')!.textContent).toBe(
      `Remove "New conversation" from Alweice Hub? The conversation stays in work's own history; you can add it back later.`,
    )
    buttonIn('Remove').click()
    await settle()
    expect(dialog()!.querySelector('[role=alert]')!.textContent!.trim()).toBe(
      'Try again in a moment.',
    )
    expect(cardIds()).toEqual(['S3', 'S2', 'S1'])

    // Then removed.
    answer('DELETE /api/sessions/S2', { status: 204 })
    buttonIn('Remove').click()
    await settle()
    expect(dialog()).toBeNull()
    expect(calls.filter((c) => c.method === 'DELETE').map((c) => c.path)).toEqual([
      '/api/sessions/S2',
      '/api/sessions/S2',
    ])
    expect(cardIds()).toEqual(['S3', 'S1'])

    // Already gone counts as removed.
    answer('DELETE /api/sessions/S1', error(404, 'SESSION_NOT_FOUND', 'Session not found.'))
    await del()[1]!.trigger('click')
    await settle()
    buttonIn('Remove').click()
    await settle()
    expect(dialog()).toBeNull()
    expect(cardIds()).toEqual(['S3'])
  })

  it('sidebar footer buttons', async () => {
    await mountSidebar('/', [sessionOf('S1')])
    const settings = byTest('agent-settings')
    expect(settings.attributes('aria-label')).toBe('Agent settings')
    expect(settings.attributes('data-tip')).toBe('Agent settings')
    await settings.trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/agents')

    const theme = byTest('theme')
    expect(theme.attributes('aria-label')).toBe('Color theme')
    expect(theme.attributes('data-tip')).toBe('Light')
    await theme.trigger('click')
    expect(document.documentElement.dataset.theme).toBe('light')
    expect(theme.attributes('data-tip')).toBe('Monokai')
    await theme.trigger('click')
    expect(document.documentElement.dataset.theme).toBe('monokai')

    session.signedIn = true
    answer('POST /api/auth/logout', { status: 204 })
    const out = byTest('sign-out')
    expect(out.attributes('aria-label')).toBe('Sign out')
    expect(out.attributes('data-tip')).toBe('Sign out')
    await out.trigger('click')
    await settle()
    expect(calls.some((c) => c.method === 'POST' && c.path === '/api/auth/logout')).toBe(true)
    expect(session.signedIn).toBe(false)
    expect(session.signedOutNotice).toBe(false)
    expect(router.currentRoute.value.path).toBe('/login')
  })

  it('ui opens the old dialogs', async () => {
    await mountSidebar('/', [sessionOf('S2', { cwd: 'D:\\work\\repo' }), sessionOf('S1')])
    const top = byTest('new-session')
    expect(top.attributes('aria-label')).toBe('New conversation')
    expect(top.attributes('data-tip')).toBe('New conversation')
    await top.trigger('click')
    expect(ui.dialog).toBe('newConversation')
    expect(ui.preset).toBeNull()
    closeDialog()

    const inFolder = w.findAll('[data-test=new-in-folder]')[0]!
    expect(inFolder.attributes('aria-label')).toBe('New conversation in repo')
    expect(inFolder.attributes('data-tip')).toBe('New conversation in repo')
    await inFolder.trigger('click')
    expect(ui.dialog).toBe('newConversation')
    expect(ui.preset).toEqual({ cwd: 'D:\\work\\repo' })
    closeDialog()

    const existing = byTest('add-existing')
    expect(existing.text()).toBe('Add existing session')
    await existing.trigger('click')
    expect(ui.dialog).toBe('addExisting')
    closeDialog()

    // The old New session dialog with the folder filled in, still to be changed.
    answer('GET /api/agents', { status: 200, body: { agents: AGENTS } })
    const dialog = mount(NewSessionDialog, {
      props: { presetCwd: 'D:\\work\\repo' },
      global: { plugins: [router] },
      attachTo: document.body,
    })
    await settle()
    const folder = dialog.get<HTMLInputElement>('#new-session-folder')
    expect(folder.element.value).toBe('D:\\work\\repo')
    await folder.setValue('/elsewhere')
    expect(folder.element.value).toBe('/elsewhere')
    dialog.unmount()
  })

  it('the sidebar says when there is nothing to show', async () => {
    await mountSidebar('/', null)
    expect(byTest('sessions-loading').text()).toBe('Loading…')
    w.unmount()
    await mountSidebar('/', null, [])
    expect(byTest('sidebar-no-agents').text()).toBe('No agents registered yet.')
    w.unmount()
    await mountSidebar('/', [])
    expect(byTest('sidebar-no-sessions').text()).toBe('No conversations on this machine yet')
    expect(w.find('[data-test=next-waiting]').exists()).toBe(false)
  })
})
