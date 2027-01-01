import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { defineComponent, type EffectScope, effectScope, h, ref } from 'vue'
import { createMemoryHistory, type Router } from 'vue-router'
import type {
  Agent,
  BackgroundItem,
  MachineView,
  Session,
  SessionFolder,
  Terminal,
} from '../src/api'
import markColor from '../src/assets/alweice-mark-small.svg'
import markWhite from '../src/assets/alweice-mark-white.svg'
import MachineRow from '../src/components/sidebar/MachineRow.vue'
import MachineSection from '../src/components/sidebar/MachineSection.vue'
import Sidebar from '../src/components/sidebar/Sidebar.vue'
import { agentLogos } from '../src/components/ui/agentLogos'
import { lockState } from '../src/lock'
import { makeRouter } from '../src/router'
import { session } from '../src/session'
import { machineOf } from '../src/machines'
import {
  addSession,
  resetSessions,
  sessionsState,
  startSeenReporter,
  startSessions,
  type SessionStatus,
} from '../src/sessions'
import { readTerminals } from '../src/terminals'
import { texts } from '../src/texts'
import { useTheme } from '../src/theme'
import { closeDialog, setDrawer, setRightDrawer, ui } from '../src/ui'
import { closeRightPanel, resetRightPanel, rightPanel } from '../src/workspace/layout'
import { isViewShown, showRight } from '../src/workspace/rightView'
import { activeTab, openDiff, startTabs } from '../src/workspace/tabs'
import {
  answer,
  aSchedule,
  aTerminal,
  calls,
  error,
  lastSocket,
  later,
  open,
  router as appRouter,
  sessionOf,
  settle as settleApp,
  state,
  useFakeCore,
  wrapper,
} from './harness'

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
let tabsScope: EffectScope | undefined

beforeEach(() => {
  localStorage.removeItem('alweice-hub-sidebar')
  localStorage.removeItem('alweice-hub-folders')
  localStorage.removeItem('alweice-hub-sidebar-view')
  localStorage.removeItem('alweice-hub-theme')
  localStorage.removeItem('alweice-hub-usage-panel')
  useTheme().value = 'monokai'
  closeDialog()
})

afterEach(() => {
  w?.unmount()
  tabsScope?.stop()
  vi.useRealTimers()
})

async function settle() {
  for (let i = 0; i < 4; i++) {
    await flushPromises()
    await router.isReady()
  }
}

function followAddress() {
  tabsScope?.stop()
  tabsScope = effectScope()
  tabsScope.run(() => startTabs(router))
}

async function mountSidebar(
  path: string,
  sessions: Session[] | null,
  agents: Agent[] = AGENTS,
  terminals: Terminal[] = [],
) {
  answer('GET /api/terminals', { status: 200, body: { terminals } })
  await readTerminals('local')
  sessionsState.sessions = sessions
  sessionsState.agents = agents
  sessionsState.hasAgents = agents.length > 0
  router = makeRouter(createMemoryHistory())
  await router.push(path)
  followAddress()
  w = mount(Sidebar, {
    props: { width: 280, 'onUpdate:width': (v: number) => w.setProps({ width: v }) },
    global: { plugins: [router] },
    attachTo: document.body,
  })
  await settle()
}

async function remount() {
  const path = router.currentRoute.value.fullPath
  w.unmount()
  await mountSidebar(path, sessionsState.sessions, sessionsState.agents ?? [])
}

const cards = () => w.findAll('[data-test=session]')
const cardIds = () => cards().map((c) => c.attributes('href')!.replace('/sessions/', ''))
const textsOf = (t: string) => w.findAll(`[data-test=${t}]`).map((n) => n.text())
const projectNames = () => textsOf('project-name')
const projects = () => w.findAll('[data-test=project]')
const projectOf = (name: string) =>
  projects().find((p) => p.get('[data-test=project-name]').text() === name)!
const workspaces = () => w.findAll('[data-test=workspace]')
const workspaceOf = (label: string) =>
  workspaces().find((x) => x.get('[data-test=workspace-label]').text() === label)!
const rowOf = (group: ReturnType<typeof projects>[number]) => group.get(':scope > div')
const saved = () =>
  (JSON.parse(localStorage.getItem('alweice-hub-sidebar-view') ?? '{}') as { collapsed?: string[] })
    .collapsed ?? []

const baseName = (p: string) => p.split('/').filter(Boolean).pop()!

function inRepo(
  cwd: string,
  root: string,
  branch: string | null,
  over: Partial<SessionFolder> = {},
): SessionFolder {
  const inMain = cwd === root || cwd.startsWith(`${root}/`)
  return {
    key: cwd,
    kind: inMain ? 'main' : 'worktree',
    repo: { key: root, name: baseName(root), root },
    subpath: cwd.startsWith(`${root}/`) ? cwd.slice(root.length + 1) : null,
    branch,
    head: branch === null ? 'abc1234' : null,
    gitError: null,
    missing: false,
    ...over,
  }
}

const plain = (cwd: string, over: Partial<SessionFolder> = {}): SessionFolder => ({
  key: cwd,
  kind: 'plain',
  repo: null,
  subpath: null,
  branch: null,
  head: null,
  gitError: null,
  missing: false,
  ...over,
})

const sessionIn = (id: string, folder: SessionFolder, over: Partial<Session> = {}) =>
  sessionOf(id, { cwd: folder.key, folder, ...over })
const byTest = (t: string) => w.get(`[data-test=${t}]`)

const itemOf = (id: string) =>
  w.findAll('li').find((li) => li.find(`[href="/sessions/${id}"]`).exists())!
const renameOf = (id: string) => itemOf(id).get('[data-test=rename-session]')
const titleIn = (id: string) => itemOf(id).get('[data-test=session-title]').text()
const puts = () => calls.filter((c) => c.method === 'PUT').map((c) => [c.path, c.body])

function retitle(id: string, title: string) {
  sessionsState.sessions = sessionsState.sessions!.map((s) => (s.id === id ? { ...s, title } : s))
}
const cardOf = (id: string) => cards().find((c) => c.attributes('href') === `/sessions/${id}`)!

describe('sidebar', () => {
  it('projects and workspaces', async () => {
    const root = '/r/app'
    await mountSidebar('/', [
      sessionIn('S3', inRepo(root, root, 'main'), { title: '' }),
      sessionIn('S2', inRepo('/r/app-wt1', root, 'feat-a'), { agentId: 'A9', agentName: 'gone' }),
      sessionIn('S1', inRepo('/r/app-wt2', root, 'feat-b'), {
        agentId: 'A2',
        agentName: 'job',
        state: 'running',
      }),
    ])
    expect(w.get('aside').attributes('aria-label')).toBe('Conversations')
    expect(projects()).toHaveLength(1)
    expect(projectNames()).toEqual(['app'])
    const row = rowOf(projects()[0]!)
    expect(row.get('[data-test=project-toggle]').attributes('data-tip')).toBe(root)
    expect(row.get('[data-test=project-toggle]').attributes('aria-expanded')).toBe('true')
    expect(row.find('[data-test=project-icon]').exists()).toBe(false)
    expect(row.find('[data-test=new-in-folder]').exists()).toBe(false)
    expect(row.find('[data-test=project-hint]').exists()).toBe(false)

    expect(textsOf('workspace-label')).toEqual(['main', 'feat-a', 'feat-b'])
    expect(
      w.findAll('[data-test=workspace-icon]').map((i) => i.attributes('data-icon')),
    ).toEqual(['main', 'worktree', 'worktree'])
    expect(
      w.findAll('[data-test=workspace-toggle]').map((t) => t.attributes('data-tip')),
    ).toEqual([root, '/r/app-wt1', '/r/app-wt2'])
    expect(workspaces().map((x) => x.findAll('[data-test=new-in-folder]').length)).toEqual([
      1, 1, 1,
    ])
    const plus = workspaceOf('feat-a').get('[data-test=new-in-folder]')
    expect(plus.attributes('aria-label')).toBe('New conversation in app-wt1')
    expect(plus.attributes('data-tip')).toBe('New conversation in app-wt1')
    expect(plus.attributes('disabled')).toBeUndefined()
    await plus.trigger('click')
    expect(ui.dialog).toBe('newConversation')
    expect(ui.preset).toEqual({ cwd: '/r/app-wt1' })
    closeDialog()
    expect(workspaceOf('feat-b').findAll('[data-test=session]')).toHaveLength(1)
    expect(cardIds()).toEqual(['S3', 'S2', 'S1'])

    const [untitled, gone, other] = cards()
    const line = untitled!.findAll(':scope > span')[0]!
    expect(line.find('[role=img]').attributes('aria-label')).toBe('Ended')
    expect(line.get('[data-test=session-title]').text()).toBe('New conversation')
    expect(line.find('[data-test=session-time]').exists()).toBe(true)
    const second = untitled!.findAll(':scope > span')[1]!
    expect(second.get('path').attributes('fill')).toBe(agentLogos.claude!.color)
    expect(second.get('[data-test=session-agent]').text()).toBe('work')
    expect(other!.find('[data-test=session-agent]').text()).toBe('job')
    expect(other!.findAll(':scope > span')[1]!.find('path[fill]').exists()).toBe(false)
    expect(gone!.findAll(':scope > span')[1]!.find('path[fill]').exists()).toBe(false)
  })

  it('one workspace shows on the project row', async () => {
    await mountSidebar('/', [
      sessionIn('S4', inRepo('/r/solo', '/r/solo', 'main')),
      sessionIn('S3', inRepo('/r/app/web', '/r/app', 'main')),
      sessionIn('S2', inRepo('/r/lib-wt', '/r/lib', 'feat-x')),
      sessionIn('S1', plain('/n/notes')),
    ])
    expect(workspaces()).toHaveLength(0)
    expect(projectNames()).toEqual(['solo · main', 'app/web · main', 'lib · feat-x', 'notes'])
    expect(w.findAll('[data-test=project-icon]').map((i) => i.attributes('data-icon'))).toEqual([
      'main',
      'main',
      'worktree',
      'folder',
    ])
    expect(
      w.findAll('[data-test=project-toggle]').map((t) => t.attributes('data-tip')),
    ).toEqual(['/r/solo', '/r/app/web', '/r/lib-wt', '/n/notes'])
    expect(projects().map((p) => rowOf(p).findAll('[data-test=new-in-folder]').length)).toEqual([
      1, 1, 1, 1,
    ])
    const plus = rowOf(projectOf('notes')).get('[data-test=new-in-folder]')
    expect(plus.attributes('aria-label')).toBe('New conversation in notes')
    await plus.trigger('click')
    expect(ui.dialog).toBe('newConversation')
    expect(ui.preset).toEqual({ cwd: '/n/notes' })
    closeDialog()
    expect(cardIds()).toEqual(['S4', 'S3', 'S2', 'S1'])
    sessionsState.sessions = [sessionOf('S5', { cwd: '/u/fresh' })]
    await settle()
    expect(projectNames()).toEqual(['fresh'])
    expect(byTest('project-icon').attributes('data-icon')).toBe('folder')
  })

  it('badges and disabled plus', async () => {
    await mountSidebar('/', [
      sessionIn('S9', inRepo('/x/one/app', '/x/one/app', 'main')),
      sessionIn('S8', inRepo('/y/two/app', '/y/two/app', 'dev')),
      sessionIn('S7', inRepo('/g/broken', '/g/broken', 'main', { gitError: 'fatal: <nope>' })),
      sessionIn('S6', plain('/m/gone', { missing: true })),
      sessionIn('S5', inRepo('/d/repo', '/d/repo', 'main')),
      sessionIn('S4', inRepo('/d/repo-wt', '/d/repo', null)),
      sessionIn('S3', inRepo('/d/repo-old', '/d/repo', 'old', { missing: true })),
    ])
    const one = projectOf('app · main')
    expect(rowOf(one).get('[data-test=project-hint]').text()).toBe('one')
    expect(rowOf(one).get('[data-test=project-toggle]').attributes('data-tip')).toBe('/x/one/app')
    const two = projectOf('app · dev')
    expect(rowOf(two).get('[data-test=project-hint]').text()).toBe('two')
    expect(rowOf(two).get('[data-test=project-toggle]').attributes('data-tip')).toBe('/y/two/app')
    expect(rowOf(projectOf('repo')).find('[data-test=project-hint]').exists()).toBe(false)

    const broken = rowOf(projectOf('broken · main'))
    const unreadable = broken.get('[data-test=git-unreadable]')
    expect(unreadable.text()).toBe("Can't read git")
    expect(unreadable.attributes('data-tip')).toBe("Can't read git: fatal: <nope>")
    expect(broken.find('[data-test=folder-missing]').exists()).toBe(false)
    expect(broken.get('[data-test=new-in-folder]').attributes('disabled')).toBeUndefined()

    const gone = projectOf('gone')
    expect(rowOf(gone).get('[data-test=folder-missing]').text()).toBe('Folder not found')
    expect(rowOf(gone).find('[data-test=git-unreadable]').exists()).toBe(false)
    expect(rowOf(gone).get('[data-test=new-in-folder]').attributes('disabled')).toBeDefined()
    expect(gone.findAll('[data-test=session]')).toHaveLength(1)
    await gone.get('[data-test=session]').trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/sessions/S6')

    expect(textsOf('workspace-label')).toEqual(['main', 'detached @ abc1234', 'old'])
    const detached = workspaceOf('detached @ abc1234')
    expect(detached.get('[data-test=workspace-toggle]').attributes('data-tip')).toContain(
      'Not on any branch',
    )
    expect(detached.get('[data-test=new-in-folder]').attributes('disabled')).toBeUndefined()
    const old = workspaceOf('old')
    expect(old.get('[data-test=folder-missing]').text()).toBe('Folder not found')
    expect(old.get('[data-test=new-in-folder]').attributes('disabled')).toBeDefined()
    expect(old.findAll('[data-test=session]')).toHaveLength(1)
    expect(w.findAll('[data-test=folder-missing]')).toHaveLength(2)
    expect(w.findAll('[data-test=git-unreadable]')).toHaveLength(1)
  })

  it('collapse, count, worst and expand on select', async () => {
    const root = '/r/app'
    await mountSidebar('/', [
      sessionIn('S3', plain('/b')),
      sessionIn('S2', inRepo('/r/app-wt1', root, 'feat-a'), { state: 'waiting' }),
      sessionIn('S1', inRepo(root, root, 'main')),
    ])
    const appToggle = () => rowOf(projectOf('app')).get('[data-test=project-toggle]')
    expect(appToggle().attributes('aria-expanded')).toBe('true')
    expect(w.find('[data-test=group-count]').exists()).toBe(false)
    expect(w.find('[data-test=group-worst]').exists()).toBe(false)

    await appToggle().trigger('click')
    expect(appToggle().attributes('aria-expanded')).toBe('false')
    expect(cardIds()).toEqual(['S3'])
    expect(workspaces()).toHaveLength(0)
    expect(appToggle().get('[data-test=group-count]').text()).toBe('2')
    expect(appToggle().get('[data-test=group-worst]').classes()).toContain('mark-waiting')
    expect(appToggle().get('[data-test=group-worst]').attributes('aria-label')).toBe('Needs you')
    expect(saved()).toEqual(['pj:/r/app'])
    await appToggle().trigger('click')
    expect(appToggle().find('[data-test=group-count]').exists()).toBe(false)
    expect(cardIds()).toEqual(['S3', 'S2', 'S1'])

    const wsToggle = () => workspaceOf('feat-a').get('[data-test=workspace-toggle]')
    await wsToggle().trigger('click')
    expect(wsToggle().attributes('aria-expanded')).toBe('false')
    expect(cardIds()).toEqual(['S3', 'S1'])
    expect(wsToggle().get('[data-test=group-count]').text()).toBe('1')
    expect(wsToggle().get('[data-test=group-worst]').classes()).toContain('mark-waiting')
    expect(saved()).toEqual(['ws:/r/app-wt1'])

    await remount()
    expect(wsToggle().attributes('aria-expanded')).toBe('false')
    expect(cardIds()).toEqual(['S3', 'S1'])

    await appToggle().trigger('click')
    expect(saved()).toEqual(['ws:/r/app-wt1', 'pj:/r/app'])
    await router.push('/sessions/S2')
    await settle()
    expect(saved()).toEqual([])
    expect(appToggle().attributes('aria-expanded')).toBe('true')
    expect(wsToggle().attributes('aria-expanded')).toBe('true')
    expect(cardOf('S2').attributes('aria-current')).toBe('page')
    await appToggle().trigger('click')
    await settle()
    expect(appToggle().attributes('aria-expanded')).toBe('false')

    await router.push('/sessions/S5')
    await settle()
    expect(saved()).toEqual(['pj:/r/app'])
    addSession(sessionIn('S5', inRepo('/r/app-wt1', root, 'feat-a')))
    await settle()
    expect(saved()).toEqual([])
    expect(cardOf('S5').attributes('aria-current')).toBe('page')

    await appToggle().trigger('click')
    const list = sessionsState.sessions
    w.unmount()
    await mountSidebar('/sessions/S1', null)
    expect(saved()).toEqual(['pj:/r/app'])
    sessionsState.sessions = list
    await settle()
    expect(saved()).toEqual([])

    await rowOf(projectOf('b')).get('[data-test=project-toggle]').trigger('click')
    expect(saved()).toEqual(['pj:/b'])
    sessionsState.sessions = sessionsState.sessions!.filter((s) => s.cwd !== '/b')
    await settle()
    expect(saved()).toEqual([])
    addSession(sessionIn('S9', plain('/b')))
    await settle()
    expect(rowOf(projectOf('b')).get('[data-test=project-toggle]').attributes('aria-expanded')).toBe(
      'true',
    )
  })

  it('search follows the model', async () => {
    const root = '/r/app'
    await mountSidebar('/', [
      sessionIn('S4', plain('/n'), { state: 'waiting' }),
      sessionIn('S3', inRepo('/r/app-wt2', root, 'feat-b'), { state: 'running', turnRunning: true }),
      sessionIn('S2', inRepo('/r/app-wt1', root, 'feat-a'), { state: 'waiting' }),
      sessionIn('S1', inRepo(root, root, 'main')),
    ])
    const search = byTest('search')
    expect(search.attributes('type')).toBe('search')
    expect(search.attributes('placeholder')).toBe('Search title, folder, agent')
    expect(search.attributes('aria-label')).toBe('Search title, folder, agent')
    expect(w.find('[data-test=clear-search]').exists()).toBe(false)

    await search.setValue('  FEAT-B ')
    expect(cardIds()).toEqual(['S3'])
    expect(textsOf('project-name')).toEqual(['app · feat-b'])
    await search.setValue('title s1')
    expect(cardIds()).toEqual(['S1'])
    await search.setValue('/n')
    expect(cardIds()).toEqual(['S4'])
    await search.setValue('WORK')
    expect(cardIds()).toEqual(['S4', 'S3', 'S2', 'S1'])

    const clear = byTest('clear-search')
    expect(clear.attributes('aria-label')).toBe('Clear search')
    await clear.trigger('click')
    expect((search.element as HTMLInputElement).value).toBe('')
    expect(cardIds()).toEqual(['S4', 'S3', 'S2', 'S1'])

    await search.setValue('nothing like it')
    expect(cards()).toHaveLength(0)
    const none = byTest('no-matching')
    expect(none.text()).toBe('No matching conversations')
    await byTest('clear-search').trigger('click')
    expect((search.element as HTMLInputElement).value).toBe('')
    expect(cardIds()).toEqual(['S4', 'S3', 'S2', 'S1'])
    expect(w.find('[data-test=no-matching]').exists()).toBe(false)
  })

  it('card status comes from the model', async () => {
    await mountSidebar('/', [
      sessionOf('S6', { state: 'running', turnRunning: false }),
      sessionOf('S5', { state: 'running', turnRunning: true }),
      sessionOf('S4', { state: 'waiting', turnRunning: true }),
      sessionOf('S3', { state: 'ended', attention: 'failed' }),
      sessionOf('S2', { state: 'running', attention: 'done' }),
      sessionOf('S1', { state: 'ended', attention: 'done' }),
      sessionOf('S0', { state: 'ended' }),
    ])
    answer('POST /api/sessions/S1/seen', { status: 204 })
    answer('POST /api/sessions/S2/seen', { status: 204 })
    const scope = effectScope()
    try {
      scope.run(() => startSeenReporter())
      expect(cards().map((c) => c.attributes('data-status'))).toEqual([
        'idle',
        'working',
        'waiting',
        'failed',
        'done',
        'done',
        'ended',
      ])
      expect(cards().map((c) => c.get('[role=img]').attributes('aria-label'))).toEqual([
        'Idle',
        'Working',
        'Needs you',
        'Failed',
        'Done',
        'Done',
        'Ended',
      ])

      await router.push('/sessions/S2')
      await settle()
      expect(cardOf('S2').attributes('data-status')).toBe('idle')
      expect(cardOf('S1').attributes('data-status')).toBe('done')
      expect(calls.some((c) => c.method === 'POST' && c.path === '/api/sessions/S2/seen')).toBe(
        true,
      )

      expect(cards().map((c) => c.attributes('aria-current') ?? '')).toEqual([
        '',
        '',
        '',
        '',
        'page',
        '',
        '',
      ])
      const selected = cardOf('S2').classes()
      expect(selected).toContain('border-accent')
      expect(selected).toContain('shadow-[inset_3px_0_0_var(--accent)]')
      expect(cardOf('S4').classes()).toContain('border-waiting-border')
      expect(cardOf('S0').get('[data-test=session-title]').classes()).toContain('text-rail-faint')
      expect(cardOf('S5').get('[data-test=session-title]').classes()).not.toContain(
        'text-rail-faint',
      )

      await router.push('/sessions/S5')
      await settle()
      expect(cardOf('S5').attributes('aria-current')).toBe('page')
      expect(cardOf('S2').attributes('aria-current')).toBeUndefined()
      expect(cardOf('S2').classes()).not.toContain('border-accent')
    } finally {
      scope.stop()
    }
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

  it('delete asks first', async () => {
    await mountSidebar('/sessions/S1', [
      sessionOf('S3', { state: 'running', title: 'Live one', agentName: 'job' }),
      sessionOf('S2', { title: '' }),
      sessionOf('S1'),
    ])
    const del = () => w.findAll('[data-test=delete-session]')
    const dialog = () => document.querySelector('dialog')
    expect(cards()[0]!.find('[data-test=delete-session]').exists()).toBe(false)
    expect(del()[0]!.element.parentElement).toBe(cards()[0]!.element.parentElement)
    expect(del()[0]!.attributes('aria-label')).toBe('Delete “Live one”')
    expect(del()[0]!.attributes('data-tip')).toBe('Delete “Live one”')
    expect(del()[1]!.attributes('aria-label')).toBe('Delete “New conversation”')
    expect(del()[0]!.classes()).toContain('opacity-0')
    expect(del()[0]!.classes()).toContain('group-focus-within:opacity-100')
    expect(del()[0]!.classes()).toContain('group-hover:opacity-100')

    await del()[0]!.trigger('click')
    await settle()
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(dialog()!.querySelector('h2')!.textContent).toBe('Delete “Live one”')
    expect(dialog()!.querySelector('[data-test=remove-session-text]')!.textContent).toBe(
      `End and remove "Live one" from Alweice Hub? The agent will be stopped. The conversation stays in job's own history; you can bring it back later with /resume.`,
    )
    const buttonIn = (text: string) =>
      [...dialog()!.querySelectorAll('button')].find((b) => b.textContent!.trim() === text)!
    buttonIn('Cancel').click()
    await settle()
    expect(dialog()).toBeNull()
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false)
    expect(cardIds()).toEqual(['S3', 'S2', 'S1'])

    answer('DELETE /api/sessions/S2', error(409, 'BUSY', 'Try again in a moment.'))
    await del()[1]!.trigger('click')
    await settle()
    expect(dialog()!.querySelector('[data-test=remove-session-text]')!.textContent).toBe(
      `Remove "New conversation" from Alweice Hub? The conversation stays in work's own history; you can bring it back later with /resume.`,
    )
    buttonIn('Remove').click()
    await settle()
    expect(dialog()!.querySelector('[role=alert]')!.textContent!.trim()).toBe(
      'Try again in a moment.',
    )
    expect(cardIds()).toEqual(['S3', 'S2', 'S1'])

    answer('DELETE /api/sessions/S2', { status: 204 })
    buttonIn('Remove').click()
    await settle()
    expect(dialog()).toBeNull()
    expect(calls.filter((c) => c.method === 'DELETE').map((c) => c.path)).toEqual([
      '/api/sessions/S2',
      '/api/sessions/S2',
    ])
    expect(cardIds()).toEqual(['S3', 'S1'])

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
    const settings = byTest('settings')
    expect(settings.text()).toBe('Settings')
    await settings.trigger('click')
    await settle()
    expect([ui.dialog, ui.section]).toEqual(['settings', 'thisDevice'])
    expect(router.currentRoute.value.path).toBe('/')
    closeDialog()
  })

  it('the mark goes by the theme', async () => {
    await mountSidebar('/', [sessionOf('S1')])
    const theme = useTheme()
    const logo = () => byTest('brand-logo')
    expect(logo().attributes('src')).toBe(markWhite)
    expect(logo().attributes('alt')).toBe('')
    theme.value = 'light'
    await settle()
    expect(logo().attributes('src')).toBe(markColor)
    theme.value = 'monokai'
    await settle()
    expect(logo().attributes('src')).toBe(markWhite)
  })

  it('lock now button', async () => {
    session.signedIn = true
    await mountSidebar('/', [sessionOf('S1')])
    const footer = w.get('[data-test=settings]').element.parentElement!
    const order = [...footer.querySelectorAll('button')].map((b) => b.dataset.test)
    expect(order).toEqual(['settings', 'lock-now'])
    const lock = w.get('[data-test=lock-now]')
    expect(lock.attributes('aria-label')).toBe('Lock now')
    expect(lock.attributes('data-tip')).toBe('Lock now')
    await lock.trigger('click')
    expect(lockState.locked).toBe(true)
    const locks = calls.filter((c) => c.method === 'POST' && c.path === '/api/lock')
    expect(locks).toHaveLength(1)
    expect(vi.mocked(fetch).mock.calls.at(-1)![1]!.keepalive).toBe(true)
  })

  it('ui opens the new dialogs', async () => {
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
  })

  it('view options menu', async () => {
    await mountSidebar('/', [sessionOf('S1', { state: 'running' })])
    const button = byTest('view-options')
    const menu = () => byTest('view-menu')
    const isOpen = () => (menu().element as HTMLElement).dataset.shownPopover !== undefined
    const choices = () => menu().findAll('[role=menuitemradio]')
    const focused = () => document.activeElement?.getAttribute('data-test')
    expect(button.attributes('aria-label')).toBe('View options')
    expect(button.attributes('data-tip')).toBe('View options')
    expect(button.attributes('aria-haspopup')).toBe('menu')
    expect(button.attributes('aria-expanded')).toBe('false')
    expect(isOpen()).toBe(false)
    expect(byTest('search').element.parentElement!.nextElementSibling).toBe(button.element)

    await button.trigger('click')
    await settle()
    expect(isOpen()).toBe(true)
    expect(button.attributes('aria-expanded')).toBe('true')
    expect(menu().attributes('role')).toBe('menu')
    expect(textsOf('view-menu-title')).toEqual(['Group by', 'Sort by'])
    expect(choices().map((c) => c.text())).toEqual(['Project', 'Status', 'Added', 'Last sent'])
    expect(choices().map((c) => c.attributes('aria-checked'))).toEqual([
      'true',
      'false',
      'true',
      'false',
    ])
    expect(choices().map((c) => c.find('[data-test=checked]').exists())).toEqual([
      true,
      false,
      true,
      false,
    ])
    expect(focused()).toBe('group-by-project')
    await menu().trigger('keydown', { key: 'ArrowDown' })
    expect(focused()).toBe('group-by-status')
    await menu().trigger('keydown', { key: 'End' })
    expect(focused()).toBe('sort-by-lastSent')
    await menu().trigger('keydown', { key: 'ArrowDown' })
    expect(focused()).toBe('group-by-project')
    await menu().trigger('keydown', { key: 'ArrowUp' })
    expect(focused()).toBe('sort-by-lastSent')

    await byTest('group-by-status').trigger('click')
    await settle()
    expect(isOpen()).toBe(false)
    expect(document.activeElement).toBe(button.element)
    expect(w.findAll('[data-test=status-group]')).toHaveLength(1)
    expect(w.find('[data-test=project]').exists()).toBe(false)
    const view = () => JSON.parse(localStorage.getItem('alweice-hub-sidebar-view')!)
    expect(view().groupBy).toBe('status')

    await button.trigger('click')
    await settle()
    await byTest('sort-by-lastSent').trigger('click')
    await settle()
    expect(isOpen()).toBe(false)
    expect(view().sortBy).toBe('lastSent')
    await button.trigger('click')
    await settle()
    expect(choices().map((c) => c.attributes('aria-checked'))).toEqual([
      'false',
      'true',
      'false',
      'true',
    ])
    expect(byTest('sort-by-lastSent').find('[data-test=checked]').exists()).toBe(true)
    expect(byTest('sort-by-added').find('[data-test=checked]').exists()).toBe(false)

    await menu().trigger('keydown', { key: 'Escape' })
    await settle()
    expect(isOpen()).toBe(false)
    expect(button.attributes('aria-expanded')).toBe('false')
    expect(document.activeElement).toBe(button.element)

    await button.trigger('click')
    await settle()
    expect(isOpen()).toBe(true)
    document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }))
    await settle()
    expect(isOpen()).toBe(false)
    await button.trigger('click')
    await settle()
    await button.trigger('click')
    await settle()
    expect(isOpen()).toBe(false)
  })

  it('status mode', async () => {
    localStorage.setItem(
      'alweice-hub-sidebar-view',
      JSON.stringify({ groupBy: 'status', sortBy: 'added', collapsed: [] }),
    )
    const work = [{ id: 'a1', kind: 'subagent' as const, description: '', startedAt: null }]
    await mountSidebar('/', [
      sessionOf('S7', { state: 'running', background: work }),
      sessionOf('S6', { state: 'running', turnRunning: false }),
      sessionOf('S5', { state: 'ended' }),
      sessionOf('S4', { state: 'running', turnRunning: true }),
      sessionOf('S3', { state: 'running', turnRunning: false }),
      sessionOf('S2', { state: 'waiting', turnRunning: true }),
      sessionOf('S1', { state: 'ended', attention: 'failed' }),
    ])
    const groups = () => w.findAll('[data-test=status-group]')
    expect(groups().map((g) => g.attributes('data-status'))).toEqual([
      'waiting',
      'failed',
      'working',
      'background',
      'idle',
      'ended',
    ])
    expect(textsOf('status-group-label')).toEqual([
      'Needs you',
      'Failed',
      'Working',
      'Background',
      'Idle',
      'Ended',
    ])
    expect(
      groups().map((g) => g.get('[data-test=status-group-toggle] .mark').classes()),
    ).toEqual([
      ['mark', 'mark-waiting'],
      ['mark', 'mark-failed'],
      ['mark', 'mark-working'],
      ['mark', 'mark-background'],
      ['mark', 'mark-idle'],
      ['mark', 'mark-ended'],
    ])
    expect(groups().map((g) => g.findAll('[data-test=session]').map((c) => c.attributes('href'))))
      .toEqual([
        ['/sessions/S2'],
        ['/sessions/S1'],
        ['/sessions/S4'],
        ['/sessions/S7'],
        ['/sessions/S6', '/sessions/S3'],
        ['/sessions/S5'],
      ])
    expect(w.find('[data-test=project]').exists()).toBe(false)
    expect(w.find('[data-test=new-in-folder]').exists()).toBe(false)
    expect(w.find('[data-test=group-count]').exists()).toBe(false)

    const idle = () => groups()[4]!
    const toggle = () => idle().get('[data-test=status-group-toggle]')
    expect(toggle().attributes('aria-expanded')).toBe('true')
    await toggle().trigger('click')
    expect(toggle().attributes('aria-expanded')).toBe('false')
    expect(idle().findAll('[data-test=session]')).toHaveLength(0)
    expect(idle().get('[data-test=group-count]').text()).toBe('2')
    expect(idle().find('[data-test=group-worst]').exists()).toBe(false)
    expect(cardIds()).toEqual(['S2', 'S1', 'S4', 'S7', 'S5'])
    expect(saved()).toEqual(['st:idle'])
    await remount()
    expect(idle().findAll('[data-test=session]')).toHaveLength(0)
    await toggle().trigger('click')
    expect(idle().findAll('[data-test=session]')).toHaveLength(2)
    expect(saved()).toEqual([])
  })

  it('collapsed projects are kept while grouped by status', async () => {
    const root = '/r/app'
    await mountSidebar('/', [
      sessionIn('S2', inRepo(root, root, 'main')),
      sessionIn('S1', plain('/w/notes')),
    ])
    await rowOf(projectOf('app · main')).get('[data-test=project-toggle]').trigger('click')
    expect(saved()).toEqual([`pj:${root}`])
    const pick = async (choice: string) => {
      await byTest('view-options').trigger('click')
      await settle()
      await byTest(choice).trigger('click')
      await settle()
    }
    await pick('group-by-status')
    expect(w.find('[data-test=project]').exists()).toBe(false)
    expect(saved()).toEqual([`pj:${root}`])
    await remount()
    await pick('group-by-project')
    expect(saved()).toEqual([`pj:${root}`])
    expect(
      rowOf(projectOf('app · main')).get('[data-test=project-toggle]').attributes('aria-expanded'),
    ).toBe('false')
    expect(cardIds()).toEqual(['S1'])
  })

  it('card second line', async () => {
    const root = '/r/app'
    await mountSidebar('/', [
      sessionIn('S2', inRepo(root, root, 'main')),
      sessionIn('S1', plain('/w/notes'), { agentId: 'A2', agentName: 'job' }),
    ])
    for (const c of cards()) {
      expect(c.find('[data-test=session-where]').exists()).toBe(false)
      expect(c.find('svg').exists()).toBe(true)
    }
    expect(textsOf('session-agent')).toEqual(['work', 'job'])

    await byTest('view-options').trigger('click')
    await settle()
    await byTest('group-by-status').trigger('click')
    await settle()
    expect(w.find('[data-test=session-agent]').exists()).toBe(false)
    const where = w.findAll('[data-test=session-where]')
    expect(where.map((x) => x.text())).toEqual(['app · main', 'notes'])
    expect(where.map((x) => x.attributes('data-tip'))).toEqual([root, '/w/notes'])
    expect(where.map((x) => x.classes())).toEqual([
      expect.arrayContaining(['truncate']),
      expect.arrayContaining(['truncate']),
    ])
    for (const c of cards()) {
      const line = c.get('[data-test=session-where]').element.parentElement!
      expect(line.firstElementChild).not.toBe(c.get('[data-test=session-where]').element)
    }

    await byTest('view-options').trigger('click')
    await settle()
    await byTest('group-by-project').trigger('click')
    await settle()
    expect(w.find('[data-test=session-where]').exists()).toBe(false)
    expect(textsOf('session-agent')).toEqual(['work', 'job'])
  })
  it('cards show how much runs in the background', async () => {
    const work: BackgroundItem[] = [
      { id: 'a1', kind: 'subagent', description: 'wait', startedAt: null },
      { id: 'b1', kind: 'shell', description: 'sleep 30', startedAt: 1796973435030 },
    ]
    const { background: _, ...older } = sessionOf('S1', { state: 'running' })
    await mountSidebar('/', [
      sessionOf('S5', { state: 'running', background: work }),
      sessionOf('S4', { state: 'running', background: [] }),
      sessionOf('S3', { state: 'running', turnRunning: true, background: work }),
      sessionOf('S2', { state: 'running', attention: 'done', background: work }),
      older as Session,
    ])
    const countOf = (id: string) => cardOf(id).find('[data-test=background-count]')
    const line = cardOf('S5').get('[data-test=session-agent]').element.parentElement!
    expect(line.lastElementChild).toBe(countOf('S5').element)
    expect(countOf('S5').text()).toBe('2')
    expect(countOf('S5').attributes('data-tip')).toBe('1 subagent · 1 shell')
    expect(countOf('S4').exists()).toBe(false)
    expect(countOf('S1').exists()).toBe(false)
    expect(cardOf('S3').attributes('data-status')).toBe('working')
    expect(countOf('S3').text()).toBe('2')
    expect(cardOf('S2').attributes('data-status')).toBe('done')
    expect(countOf('S2').text()).toBe('2')

    await byTest('view-options').trigger('click')
    await settle()
    await byTest('group-by-status').trigger('click')
    await settle()
    expect(cardOf('S5').attributes('data-status')).toBe('background')
    const whereLine = cardOf('S5').get('[data-test=session-where]').element.parentElement!
    expect(whereLine.lastElementChild).toBe(countOf('S5').element)
  })
  it('pinned section', async () => {
    const root = '/r/app'
    await mountSidebar('/', [
      sessionIn('S4', inRepo(root, root, 'main')),
      sessionIn('S3', inRepo(root, root, 'main'), { pinnedAt: 100, state: 'waiting' }),
      sessionIn('S2', plain('/w/notes'), { pinnedAt: 200, state: 'running' }),
      sessionIn('S1', plain('/w/notes')),
    ])
    const pinned = () => w.find('[data-test=pinned]')
    const pinnedIds = () =>
      pinned()
        .findAll('[data-test=session]')
        .map((c) => c.attributes('href')!.replace('/sessions/', ''))
    expect(pinned().element.parentElement!.querySelector('section')).toBe(pinned().element)
    expect(pinned().get('[data-test=pinned-label]').text()).toBe('Pinned')
    expect(pinnedIds()).toEqual(['S2', 'S3'])
    expect(pinned().findAll('[data-test=session-where]').map((x) => x.text())).toEqual([
      'notes',
      'app · main',
    ])
    expect(pinned().find('[data-test=session-agent]').exists()).toBe(false)
    expect(cardIds()).toEqual(['S2', 'S3', 'S4', 'S1'])
    expect(projects().map((p) => p.findAll('[data-test=session]').length)).toEqual([1, 1])
    expect(textsOf('session-agent')).toEqual(['work', 'work'])
    expect(pinned().find('[data-test=new-in-folder]').exists()).toBe(false)

    const toggle = () => pinned().get('[data-test=pinned-toggle]')
    expect(toggle().attributes('aria-expanded')).toBe('true')
    expect(pinned().find('[data-test=group-count]').exists()).toBe(false)
    await toggle().trigger('click')
    expect(toggle().attributes('aria-expanded')).toBe('false')
    expect(pinnedIds()).toEqual([])
    expect(pinned().get('[data-test=group-count]').text()).toBe('2')
    expect(pinned().get('[data-test=group-worst]').attributes('aria-label')).toBe('Needs you')
    expect(saved()).toEqual(['pinned'])
    await toggle().trigger('click')
    expect(pinnedIds()).toEqual(['S2', 'S3'])

    const search = byTest('search')
    await search.setValue('title s3')
    expect(pinnedIds()).toEqual(['S3'])
    expect(cardIds()).toEqual(['S3'])
    expect(w.find('[data-test=no-matching]').exists()).toBe(false)
    await search.setValue('nothing like it')
    expect(pinned().exists()).toBe(false)
    expect(w.find('[data-test=no-matching]').exists()).toBe(true)
    await byTest('clear-search').trigger('click')
    expect(pinnedIds()).toEqual(['S2', 'S3'])
    expect(cardIds()).toEqual(['S2', 'S3', 'S4', 'S1'])

    await byTest('view-options').trigger('click')
    await settle()
    await byTest('group-by-status').trigger('click')
    await settle()
    expect(pinned().element.parentElement!.querySelector('section')).toBe(pinned().element)
    expect(pinnedIds()).toEqual(['S2', 'S3'])
    expect(cardIds()).toEqual(['S2', 'S3', 'S4', 'S1'])
    expect(w.findAll('[data-test=status-group]').map((g) => g.attributes('data-status'))).toEqual([
      'ended',
    ])

    sessionsState.sessions = sessionsState.sessions!.map((s) => ({ ...s, pinnedAt: null }))
    await settle()
    expect(pinned().exists()).toBe(false)
  })

  it('every card list is marked', async () => {
    const root = '/r/app'
    await mountSidebar('/', [
      sessionIn('S5', inRepo(root, root, 'main')),
      sessionIn('S4', inRepo('/r/app-wt1', root, 'feat-a')),
      sessionIn('S3', inRepo('/r/solo', '/r/solo', 'main')),
      sessionIn('S2', plain('/w/notes'), { pinnedAt: 100 }),
      sessionIn('S1', plain('/w/notes')),
    ])
    const lists = () => w.findAll('[data-test=card-list]')
    const expectCardLists = () => {
      for (const l of lists()) {
        expect(l.element.tagName).toBe('UL')
        expect(l.element.children.length).toBeGreaterThan(0)
        for (const li of Array.from(l.element.children)) {
          expect(li.tagName).toBe('LI')
          expect(li.querySelector('[data-test=session]')).not.toBeNull()
        }
      }
    }
    expect(workspaces()).toHaveLength(2)
    for (const ws of workspaces()) {
      expect(ws.findAll('[data-test=card-list]')).toHaveLength(1)
    }
    for (const name of ['solo · main', 'notes']) {
      const list = projectOf(name).findAll('[data-test=card-list]')
      expect(list).toHaveLength(1)
      expect(list[0]!.element.parentElement).toBe(projectOf(name).element)
    }
    expect(w.get('[data-test=pinned]').findAll('[data-test=card-list]')).toHaveLength(1)
    expect(lists()).toHaveLength(5)
    expectCardLists()

    w.unmount()
    localStorage.setItem(
      'alweice-hub-sidebar-view',
      JSON.stringify({ groupBy: 'status', sortBy: 'added', collapsed: [] }),
    )
    await mountSidebar('/', [
      sessionOf('S3', { state: 'running', turnRunning: true }),
      sessionOf('S2', { state: 'waiting' }),
      sessionOf('S1', { state: 'ended' }),
    ])
    const groups = w.findAll('[data-test=status-group]')
    expect(groups).toHaveLength(3)
    for (const g of groups) {
      expect(g.findAll('[data-test=card-list]')).toHaveLength(1)
    }
    expect(lists()).toHaveLength(3)
    expectCardLists()
  })

  it('pin button', async () => {
    await mountSidebar('/', [sessionOf('S2'), sessionOf('S1', { pinnedAt: 100 })])
    const itemOf = (id: string) =>
      w.findAll('li').find((li) => li.find(`[href="/sessions/${id}"]`).exists())!
    const pinOf = (id: string) => itemOf(id).get('[data-test=pin-session]')
    const pinnedIds = () =>
      w
        .get('[data-test=pinned]')
        .findAll('[data-test=session]')
        .map((c) => c.attributes('href')!.replace('/sessions/', ''))
    const puts = () => calls.filter((c) => c.method === 'PUT').map((c) => [c.path, c.body])

    expect(pinOf('S2').attributes('aria-label')).toBe('Pin')
    expect(pinOf('S2').attributes('data-tip')).toBe('Pin')
    const onHover = [
      'opacity-0',
      'group-hover:opacity-100',
      'group-focus-within:opacity-100',
      'max-md:opacity-100',
    ]
    expect(pinOf('S2').classes()).toEqual(expect.arrayContaining(onHover))
    expect(itemOf('S2').get('[data-test=delete-session]').classes()).toEqual(
      expect.arrayContaining(onHover),
    )
    expect(pinOf('S2').get('path').attributes('fill')).toBeUndefined()
    expect(itemOf('S2').get('[data-test=session-time]').classes()).toContain('min-w-10')
    expect(pinOf('S2').element.closest('a')).toBeNull()
    expect(pinOf('S2').element.parentElement).toBe(
      itemOf('S2').get('[data-test=delete-session]').element.parentElement,
    )
    expect(pinOf('S1').attributes('aria-label')).toBe('Unpin')
    expect(pinOf('S1').attributes('data-tip')).toBe('Unpin')
    expect(pinOf('S1').classes()).not.toContain('opacity-0')
    expect(pinOf('S1').get('path').attributes('fill')).toBe('currentColor')

    const put = later()
    answer('PUT /api/sessions/S2/pin', put.reply)
    await pinOf('S2').trigger('click')
    await settle()
    expect(puts()).toEqual([['/api/sessions/S2/pin', '{"pinned":true}']])
    expect(pinOf('S2').attributes('disabled')).toBeDefined()
    put.give({ status: 200, body: sessionOf('S2', { pinnedAt: 200 }) })
    await settle()
    expect(pinOf('S2').attributes('disabled')).toBeUndefined()
    expect(pinOf('S2').attributes('aria-label')).toBe('Pin')
    expect(pinnedIds()).toEqual(['S1'])
    sessionsState.sessions = sessionsState.sessions!.map((s) =>
      s.id === 'S2' ? { ...s, pinnedAt: 200 } : s,
    )
    await settle()
    expect(pinnedIds()).toEqual(['S2', 'S1'])
    expect(pinOf('S2').attributes('aria-label')).toBe('Unpin')

    answer('PUT /api/sessions/S1/pin', { status: 200, body: sessionOf('S1') })
    await pinOf('S1').trigger('click')
    await settle()
    expect(puts().at(-1)).toEqual(['/api/sessions/S1/pin', '{"pinned":false}'])
    expect(pinnedIds()).toEqual(['S2', 'S1'])

    const again = later()
    answer(
      'PUT /api/sessions/S2/pin',
      error(404, 'SESSION_NOT_FOUND', 'Session not found.'),
      again.reply,
    )
    await pinOf('S2').trigger('click')
    await settle()
    const shown = itemOf('S2').get('[data-test=pin-error]')
    expect(shown.attributes('role')).toBe('alert')
    expect(shown.text()).toBe('Session not found.')
    expect(pinOf('S2').attributes('disabled')).toBeUndefined()
    await pinOf('S2').trigger('click')
    await settle()
    expect(itemOf('S2').find('[data-test=pin-error]').exists()).toBe(false)
    expect(puts().at(-1)).toEqual(['/api/sessions/S2/pin', '{"pinned":false}'])
    again.give({ status: 200, body: sessionOf('S2') })
    await settle()
    expect(itemOf('S2').find('[data-test=pin-error]').exists()).toBe(false)

    answer('PUT /api/sessions/S2/pin', 'network-error')
    await pinOf('S2').trigger('click')
    await settle()
    expect(itemOf('S2').find('[data-test=pin-error]').exists()).toBe(false)
    expect(pinOf('S2').attributes('disabled')).toBeUndefined()
  })

  it('rename button', async () => {
    await mountSidebar('/', [sessionOf('S2'), sessionOf('S1', { pinnedAt: 100 })])
    for (const id of ['S1', 'S2']) {
      const pencil = renameOf(id)
      expect(pencil.attributes('type')).toBe('button')
      expect(pencil.attributes('aria-label')).toBe('Rename')
      expect(pencil.attributes('data-tip')).toBe('Rename')
      expect(pencil.classes()).toEqual(
        expect.arrayContaining([
          'right-[3.625rem]',
          'opacity-0',
          'group-hover:opacity-100',
          'group-focus-within:opacity-100',
          'max-md:opacity-100',
        ]),
      )
      expect(pencil.find('svg').exists()).toBe(true)
      expect(pencil.element.closest('a')).toBeNull()
      expect(pencil.element.parentElement).toBe(
        itemOf(id).get('[data-test=delete-session]').element.parentElement,
      )
      expect(pencil.element.nextElementSibling).toBe(
        itemOf(id).get('[data-test=delete-session]').element,
      )
      const time = itemOf(id).get('[data-test=session-time]')
      expect(time.classes()).toEqual(
        expect.arrayContaining([
          'max-md:mr-[4.625rem]',
          'md:group-hover:mr-[1.625rem]',
          'md:group-focus-within:mr-[1.625rem]',
          'min-w-10',
        ]),
      )
      expect(time.classes()).not.toContain('max-md:mr-12')
    }
  })

  it('rename opens a field in the card', async () => {
    await mountSidebar('/', [sessionOf('S3', { title: '' }), sessionOf('S2'), sessionOf('S1')])
    ui.drawer = true
    await renameOf('S2').trigger('click')
    const field = itemOf('S2').get('[data-test=rename-input]')
    const el = field.element as HTMLInputElement
    expect(el.closest('a')).toBeNull()
    expect(el.value).toBe('Title S2')
    expect(document.activeElement).toBe(el)
    expect([el.selectionStart, el.selectionEnd]).toEqual([0, 'Title S2'.length])
    expect(el.placeholder).toBe('New conversation')
    expect(itemOf('S2').get('[data-test=session-time]').classes()).toContain('invisible')
    expect(itemOf('S1').get('[data-test=session-time]').classes()).not.toContain('invisible')
    for (const t of ['delete-session', 'pin-session']) {
      expect(itemOf('S2').get(`[data-test=${t}]`).attributes('disabled')).toBeUndefined()
    }
    await field.trigger('click')
    await settle()
    expect(router.currentRoute.value.fullPath).toBe('/')
    expect(ui.drawer).toBe(true)
    ui.drawer = false

    await renameOf('S3').trigger('click')
    const empty = itemOf('S3').get('[data-test=rename-input]').element as HTMLInputElement
    expect(empty.value).toBe('')
    expect(empty.placeholder).toBe('New conversation')
    expect(itemOf('S2').find('[data-test=rename-input]').exists()).toBe(false)
  })

  it('rename waits for the list', async () => {
    await mountSidebar('/', [sessionOf('S2'), sessionOf('S1')])
    const put = later()
    answer('PUT /api/sessions/S2/title', put.reply)
    await renameOf('S2').trigger('click')
    const field = () => itemOf('S2').find('[data-test=rename-input]')
    await field().setValue('新名字')
    await field().trigger('keydown', { key: 'Enter' })
    await settle()
    expect(puts()).toEqual([['/api/sessions/S2/title', '{"title":"新名字"}']])
    expect(field().attributes('disabled')).toBeDefined()
    await field().trigger('keydown', { key: 'Enter' })
    await settle()
    expect(puts()).toHaveLength(1)

    put.give({ status: 200, body: sessionOf('S2', { title: '新名字' }) })
    await settle()
    expect(field().exists()).toBe(true)
    expect(field().attributes('disabled')).toBeDefined()
    retitle('S2', '新名字')
    await settle()
    expect(field().exists()).toBe(false)
    expect(titleIn('S2')).toBe('新名字')
    expect(document.activeElement).toBe(renameOf('S2').element)
    expect(titleIn('S1')).toBe('Title S1')
    expect(itemOf('S1').find('[data-test=rename-input]').exists()).toBe(false)
    expect(renameOf('S1').attributes('disabled')).toBeUndefined()
    expect(itemOf('S1').get('[data-test=session-time]').classes()).not.toContain('invisible')

    const next = later()
    answer('PUT /api/sessions/S2/title', next.reply)
    await renameOf('S2').trigger('click')
    await field().setValue('Third')
    await field().trigger('keydown', { key: 'Enter' })
    await settle()
    retitle('S2', 'Third')
    await settle()
    expect(field().exists()).toBe(true)
    next.give({ status: 200, body: sessionOf('S2', { title: 'Third' }) })
    await settle()
    expect(field().exists()).toBe(false)
    expect(titleIn('S2')).toBe('Third')

    const agentFirst = later()
    answer('PUT /api/sessions/S2/title', agentFirst.reply)
    await renameOf('S2').trigger('click')
    await field().setValue('Fourth')
    await field().trigger('keydown', { key: 'Enter' })
    await settle()
    retitle('S2', 'From the agent')
    agentFirst.give({ status: 200, body: sessionOf('S2', { title: 'Fourth' }) })
    await settle()
    expect(field().exists()).toBe(false)
    expect(titleIn('S2')).toBe('From the agent')
  })

  it("rename shows the core's refusal", async () => {
    await mountSidebar('/', [sessionOf('S2'), sessionOf('S1')])
    const field = () => itemOf('S2').find('[data-test=rename-input]')
    answer(
      'PUT /api/sessions/S2/title',
      error(400, 'BAD_REQUEST', 'The name can be at most 200 characters.'),
    )
    await renameOf('S2').trigger('click')
    await field().setValue('Too long')
    await field().trigger('keydown', { key: 'Enter' })
    await settle()
    expect(field().exists()).toBe(false)
    expect(titleIn('S2')).toBe('Title S2')
    const shown = itemOf('S2').get('[data-test=rename-error]')
    expect(shown.attributes('role')).toBe('alert')
    expect(shown.text()).toBe('The name can be at most 200 characters.')
    expect(itemOf('S1').find('[data-test=rename-error]').exists()).toBe(false)
    await renameOf('S2').trigger('click')
    expect(itemOf('S2').find('[data-test=rename-error]').exists()).toBe(false)
    await field().trigger('keydown', { key: 'Escape' })
    await settle()

    for (const reply of ['network-error', error(500, 'INTERNAL', 'boom')] as const) {
      answer('PUT /api/sessions/S2/title', reply)
      await renameOf('S2').trigger('click')
      await field().setValue('Other')
      await field().trigger('keydown', { key: 'Enter' })
      await settle()
      expect(field().exists()).toBe(false)
      expect(titleIn('S2')).toBe('Title S2')
      expect(itemOf('S2').find('[data-test=rename-error]').exists()).toBe(false)
    }
  })

  it('rename cancels', async () => {
    await mountSidebar('/', [sessionOf('S2'), sessionOf('S1')])
    const field = () => itemOf('S2').find('[data-test=rename-input]')
    await renameOf('S2').trigger('click')
    await field().setValue('Not saved')
    await field().trigger('keydown', { key: 'Escape' })
    await settle()
    expect(field().exists()).toBe(false)
    expect(titleIn('S2')).toBe('Title S2')
    expect(document.activeElement).toBe(renameOf('S2').element)

    await renameOf('S2').trigger('click')
    await field().setValue('Not saved')
    ;(field().element as HTMLInputElement).blur()
    await settle()
    expect(field().exists()).toBe(false)
    expect(titleIn('S2')).toBe('Title S2')
    expect(document.activeElement).toBe(renameOf('S2').element)
    expect(puts()).toEqual([])
  })

  it('search finds the new name', async () => {
    await mountSidebar('/', [sessionOf('S2'), sessionOf('S1')])
    retitle('S1', 'Zebra crossing')
    await settle()
    const search = byTest('search')
    await search.setValue('zebra')
    expect(cardIds()).toEqual(['S1'])
    await search.setValue('title s1')
    expect(cardIds()).toEqual([])
  })

  it('expand on select in status mode and pinned', async () => {
    localStorage.setItem(
      'alweice-hub-sidebar-view',
      JSON.stringify({ groupBy: 'status', sortBy: 'added', collapsed: ['st:idle', 'pinned'] }),
    )
    await mountSidebar('/', [
      sessionOf('S3', { state: 'running' }),
      sessionOf('S2', { state: 'running', pinnedAt: 100 }),
      sessionOf('S1', { state: 'ended' }),
    ])
    expect(cardIds()).toEqual(['S1'])
    const toggleOf = (t: string) => w.get(`[data-test=${t}]`)
    expect(toggleOf('pinned-toggle').attributes('aria-expanded')).toBe('false')
    expect(toggleOf('status-group-toggle').attributes('aria-expanded')).toBe('false')

    await router.push('/sessions/S3')
    await settle()
    expect(cardIds()).toEqual(['S3', 'S1'])
    expect(cardOf('S3').attributes('aria-current')).toBe('page')
    expect(saved()).toEqual(['pinned'])

    await router.push('/sessions/S2')
    await settle()
    expect(cardIds()).toEqual(['S2', 'S3', 'S1'])
    expect(toggleOf('pinned-toggle').attributes('aria-expanded')).toBe('true')
    expect(saved()).toEqual([])
  })
})

const machine = (id: string, over: Partial<MachineView> = {}): MachineView => ({
  id,
  name: `box-${id}`,
  target: `wc@${id}`,
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.8.0',
  remoteApi: 1,
  ...over,
})
const okList = (sessions: Session[], over: object = {}) => ({
  status: 200,
  body: { sessions, seq: 1, run: 'RM', ...over },
})

async function withMachines(
  machines: MachineView[],
  lists: Record<string, Session[]> = {},
  agents: Record<string, Agent[]> = {},
  updates: object = {},
) {
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [], ...updates } })
  for (const m of machines) {
    answer(
      `GET /api/machines/${m.id}/api/sessions`,
      okList(lists[m.id] ?? [], { offline: m.state === 'offline', incompatible: !m.compatible }),
    )
    answer(
      `GET /api/machines/${m.id}/api/agents`,
      m.state === 'offline'
        ? error(503, 'MACHINE_OFFLINE', 'offline')
        : { status: 200, body: { agents: agents[m.id] ?? [] } },
    )
  }
  answer('GET /api/sessions', okList(lists.local ?? []))
  await startSessions()
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: Object.fromEntries(machines.map((m) => [m.id, 'RM'])) },
  })
  await flushPromises()
}

function machineEvent(type: string, id: string, data: object) {
  lastSocket().serverSend({
    machine: 'local',
    seq: ++eventSeq,
    type,
    session: null,
    data: { id, ...data },
  })
}
let eventSeq = 1

describe('machine title row (PRD-33)', () => {
  async function mountRow(
    m: string,
    opts: { collapsed?: boolean; count?: number; worst?: SessionStatus | null } = {},
  ) {
    const collapsed = ref(opts.collapsed ?? false)
    router = makeRouter(createMemoryHistory())
    await router.push('/')
    w = mount(
      defineComponent({
        setup: () => () =>
          h(MachineRow, {
            machine: m,
            view: m === 'local' ? null : machineOf(m),
            collapsed: collapsed.value,
            count: opts.count ?? 0,
            worst: opts.worst ?? null,
            onToggle: () => (collapsed.value = !collapsed.value),
          }),
      }),
      { global: { plugins: [router] }, attachTo: document.body },
    )
    await flushPromises()
    return collapsed
  }
  const rowText = (t: string) => w.find(`[data-test=${t}]`)

  it('state and reason (V4)', async () => {
    await withMachines([machine('a', { state: 'connecting' })])
    await mountRow('a')
    expect(rowText('rail-machine-name').text()).toBe('box-a')
    expect(rowText('rail-machine-state').text()).toBe(texts.machineState.connecting)
    expect(rowText('rail-machine-reason').exists()).toBe(false)

    machineEvent('machine.state', 'a', { state: 'connected', reason: null, actions: [] })
    await flushPromises()
    expect(rowText('rail-machine-state').text()).toBe('Connected')
    expect(rowText('rail-machine-reconnect').exists()).toBe(false)

    machineEvent('machine.state', 'a', {
      state: 'offline',
      reason: 'auth_failed',
      actions: ['reconnect', 'password'],
    })
    await flushPromises()
    expect(rowText('rail-machine-state').text()).toBe('Offline')
    expect(rowText('rail-machine-reason').text()).toBe(texts.machineReason.auth_failed)
    expect(rowText('rail-machine-reason').text()).toBe('Sign-in failed')
  })

  it('this machine has its name alone', async () => {
    await withMachines([machine('a')])
    await mountRow('local')
    expect(rowText('rail-machine-name').text()).toBe('This computer')
    const absent = [
      'rail-machine-state',
      'rail-machine-reconnect',
      'rail-machine-fix',
      'rail-machine-new',
    ]
    for (const t of absent) {
      expect(rowText(t).exists()).toBe(false)
    }
  })

  it('collapse with count and worst (V5, V6)', async () => {
    await withMachines([machine('a')])
    const collapsed = await mountRow('a', { count: 2, worst: 'waiting' })
    const toggle = rowText('rail-machine-toggle')
    expect(toggle.attributes('aria-expanded')).toBe('true')
    expect(toggle.attributes('aria-label')).toBe('Collapse box-a')
    expect(rowText('rail-machine-count').exists()).toBe(false)
    expect(rowText('rail-machine-worst').exists()).toBe(false)

    await toggle.trigger('click')
    expect(collapsed.value).toBe(true)
    expect(toggle.attributes('aria-expanded')).toBe('false')
    expect(toggle.attributes('aria-label')).toBe('Expand box-a')
    expect(rowText('rail-machine-count').text()).toBe('2')
    expect(rowText('rail-machine-worst').attributes('aria-label')).toBe(texts.statusMark.waiting)
  })

  it('reconnect (V7)', async () => {
    await withMachines([machine('a', { state: 'offline', reason: 'unreachable' })])
    await mountRow('a')
    const pending = later()
    answer('POST /api/machines/a/connect', pending.reply)
    await rowText('rail-machine-reconnect').trigger('click')
    expect(calls.filter((c) => c.method === 'POST').map((c) => [c.path, c.body])).toEqual([
      ['/api/machines/a/connect', '{}'],
    ])
    expect(rowText('rail-machine-reconnect').attributes('disabled')).toBeDefined()
    pending.give({ status: 202, body: {} })
    await flushPromises()

    machineEvent('machine.state', 'a', { state: 'connecting', reason: null, actions: [] })
    await flushPromises()
    expect(rowText('rail-machine-reconnect').exists()).toBe(false)
    machineEvent('machine.state', 'a', { state: 'offline', reason: 'unreachable', actions: [] })
    await flushPromises()

    answer('POST /api/machines/a/connect', error(409, 'MACHINE_BUSY', 'Busy.'))
    await rowText('rail-machine-reconnect').trigger('click')
    await flushPromises()
    expect(rowText('rail-machine-reconnect-error').text()).toBe('Busy.')
    machineEvent('machine.state', 'a', { state: 'connecting', reason: null, actions: [] })
    await flushPromises()
    expect(rowText('rail-machine-reconnect-error').exists()).toBe(false)
  })

  it('fixes open the machines dialog (V8)', async () => {
    const cases = [
      ['password', 'Enter password again'],
      ['redeploy', 'Redeploy'],
      ['accept_host_key', 'Check the new host key'],
      ['trust_build', 'Connect anyway'],
    ] as const
    for (const [action, label] of cases) {
      closeDialog()
      await withMachines([
        machine('a', { state: 'offline', reason: 'x', actions: ['reconnect', action] }),
      ])
      await mountRow('a')
      const fix = rowText('rail-machine-fix')
      expect(fix.text()).toBe(label)
      await fix.trigger('click')
      expect([ui.dialog, ui.section]).toEqual(['settings', 'machines'])
      expect(ui.machinesOpts).toEqual({ machine: 'a', action })
      w.unmount()
      resetSessions()
    }
  })

  it('a version that does not match (V9)', async () => {
    answer('GET /api/hub', { status: 200, body: { api: 1, version: '0.8.0', pid: 1 } })
    await withMachines([machine('a', { compatible: false, remoteVersion: '0.9.0', remoteApi: 2 })])
    await mountRow('a')
    expect(rowText('rail-machine-state').text()).toBe('Connected')
    expect(rowText('rail-machine-incompatible').text()).toBe(
      texts.machineIncompatible('0.8.0', '0.9.0'),
    )
    expect(rowText('rail-machine-incompatible').text()).toBe(
      "Version doesn't match: this Hub 0.8.0, the machine 0.9.0",
    )
    expect(rowText('rail-machine-new').attributes('disabled')).toBeDefined()
    expect(rowText('rail-machine-reconnect').exists()).toBe(false)
  })

  it('new conversation on the machine (V14)', async () => {
    await withMachines([machine('a')])
    await mountRow('a')
    const plus = rowText('rail-machine-new')
    expect(plus.attributes('aria-label')).toBe('New conversation on box-a')
    await plus.trigger('click')
    expect(ui.dialog).toBe('newConversation')
    expect(ui.machine).toBe('a')

    closeDialog()
    machineEvent('machine.state', 'a', { state: 'offline', reason: 'unreachable', actions: [] })
    await flushPromises()
    expect(rowText('rail-machine-new').attributes('disabled')).toBeDefined()
    await rowText('rail-machine-new').trigger('click')
    expect(ui.dialog).toBe('none')
  })

  it('a rename shows at once (V15)', async () => {
    await withMachines([machine('a')])
    await mountRow('a')
    const before = calls.length
    machineEvent('machine.renamed', 'a', { name: 'gpu' })
    await flushPromises()
    expect(rowText('rail-machine-name').text()).toBe('gpu')
    expect(rowText('rail-machine-state').text()).toBe('Connected')
    expect(calls.length).toBe(before)
  })

  const updateFields = {
    latest: '0.9.0',
    local: { version: '0.8.0', api: 1, update: null, hasUpdate: true },
    batch: null,
  }
  const withUpdates = (m: MachineView, hasUpdate = false) => ({
    ...m,
    update: null,
    hasUpdate,
    newerThanLocal: false,
  })

  it('a machine updating says so in place of its state (V19)', async () => {
    await withMachines([withUpdates(machine('a', { actions: ['redeploy'] }), true)], {}, {}, updateFields)
    await mountRow('a')
    expect(rowText('rail-machine-fix').exists()).toBe(true)
    const rows = () => w.findAll('[data-test=rail-machine-row] > *').length
    const shape = rows()

    machineEvent('machine.update', 'a', { status: 'running' })
    await flushPromises()
    expect(rowText('rail-machine-state').text()).toBe('Updating…')
    expect(rowText('rail-machine-fix').exists()).toBe(false)
    expect(rowText('rail-machine-reconnect').exists()).toBe(false)
    expect(rowText('rail-machine-new').attributes('disabled')).toBeDefined()
    machineEvent('machine.state', 'a', { state: 'offline', reason: 'unreachable', actions: ['reconnect'] })
    await flushPromises()
    expect(rowText('rail-machine-state').text()).toBe('Updating…')
    expect(rowText('rail-machine-reconnect').exists()).toBe(false)
    machineEvent('machine.state', 'a', { state: 'connected', reason: null, actions: ['redeploy'] })
    await flushPromises()
    expect(rows()).toBeLessThanOrEqual(shape)
    expect(w.text()).not.toContain('New version')

    machineEvent('machine.update', 'a', { status: 'done', from: '0.8.0', to: '0.9.0' })
    await flushPromises()
    expect(rowText('rail-machine-state').text()).toBe('Connected')
    expect(rowText('rail-machine-fix').exists()).toBe(true)
    expect(rowText('rail-machine-new').attributes('disabled')).toBeUndefined()
  })

  it('a machine that waits to update says so, and leads to its row', async () => {
    const waits = { status: 'waiting', to: '0.9.0', for: null, sessions: [] }
    await withMachines([withUpdates(machine('a'))], {}, {}, updateFields)
    for (const id of ['a', 'local']) {
      const collapsed = await mountRow(id)
      const state = () => rowText('rail-machine-state')
      const before = state().exists() ? state().text() : null
      expect(rowText('rail-machine-waiting').exists()).toBe(false)

      machineEvent('machine.update', id, waits)
      await flushPromises()
      expect(rowText('rail-machine-waiting').text()).toBe('Waiting to update')
      expect(state().exists()).toBe(false)
      if (id === 'a') expect(rowText('rail-machine-new').attributes('disabled')).toBeUndefined()
      await rowText('rail-machine-waiting').trigger('click')
      expect([ui.dialog, ui.section]).toEqual(['settings', 'machines'])
      expect(ui.machinesOpts).toEqual({ machine: id })
      expect(collapsed.value).toBe(false)

      machineEvent('machine.update', id, { status: 'canceled' })
      await flushPromises()
      expect(rowText('rail-machine-waiting').exists()).toBe(false)
      expect(state().exists() ? state().text() : null).toBe(before)
      closeDialog()
      w.unmount()
    }
  })

  it('a version that does not match offers the update beside it (V20)', async () => {
    answer('POST /api/update', { status: 202, body: { local: false, machines: ['a'] } })
    await withMachines(
      [withUpdates(machine('a', { compatible: false, remoteVersion: '0.3.0', remoteApi: 0 }))],
      {},
      {},
      { ...updateFields, latest: null, local: { ...updateFields.local, hasUpdate: false } },
    )
    await mountRow('a')
    const line = rowText('rail-machine-incompatible').element.parentElement!
    const btn = rowText('rail-machine-update')
    expect(btn.text()).toBe('Update')
    expect(line.contains(btn.element)).toBe(true)
    expect(w.text()).not.toContain('New version')
    ;(btn.element as HTMLElement).focus()
    await btn.trigger('click')
    await flushPromises()
    const dialog = w.get('[role=dialog]')
    expect(document.getElementById(dialog.attributes('aria-labelledby')!)?.textContent).toBe(
      'Update Alweice Hub',
    )
    expect(dialog.findAll('[data-test=update-line]').map((l) => l.text())).toEqual([
      'Alweice Hub on box-a restarts.',
    ])
    await dialog.get('[data-test=update-cancel]').trigger('click')
    await flushPromises()
    expect(w.find('[role=dialog]').exists()).toBe(false)
    expect(document.activeElement).toBe(rowText('rail-machine-update').element)

    await rowText('rail-machine-update').trigger('click')
    await flushPromises()
    await w.get('[data-test=update-confirm]').trigger('click')
    await flushPromises()
    const posted = calls.filter((c) => c.method === 'POST' && c.path === '/api/update')
    expect(posted.map((c) => JSON.parse(c.body!))).toEqual([{ local: false, machines: ['a'] }])
  })

  it('a machine with a newer API offers to update this computer (V20)', async () => {
    answer('POST /api/update', { status: 202, body: { local: true, machines: [] } })
    await withMachines(
      [withUpdates(machine('a', { compatible: false, remoteVersion: '1.0.0', remoteApi: 2 }))],
      {},
      {},
      updateFields,
    )
    await mountRow('a')
    expect(rowText('rail-machine-update').exists()).toBe(false)
    const btn = rowText('rail-machine-update-local')
    expect(btn.text()).toBe('Update this computer')
    await btn.trigger('click')
    await flushPromises()
    expect(w.findAll('[data-test=update-line]').map((l) => l.text())).toEqual([
      'Alweice Hub on This computer restarts. This page loses its connection until Alweice Hub on this computer is back.',
    ])
    await w.get('[data-test=update-confirm]').trigger('click')
    await flushPromises()
    const posted = calls.filter((c) => c.method === 'POST' && c.path === '/api/update')
    expect(posted.map((c) => JSON.parse(c.body!))).toEqual([{ local: true, machines: [] }])
  })
})

describe('machine notices (PRD-33)', () => {
  async function mountSection(m: string) {
    router = makeRouter(createMemoryHistory())
    await router.push('/')
    w = mount(
      defineComponent({
        setup: () => () =>
          h(
            MachineSection,
            { machine: m, view: machineOf(m), collapsed: false, count: 1, worst: 'idle' },
            () => h('p', { 'data-test': 'conversations' }),
          ),
      }),
      { global: { plugins: [router] }, attachTo: document.body },
    )
    await flushPromises()
  }

  it('warnings show until they go (V10)', async () => {
    await withMachines([machine('a', { warnings: [{ kind: 'linger', user: 'wc' }] })])
    await mountSection('a')
    const warning = w.get('[data-test=rail-machine-warning]')
    expect(warning.text()).toBe(texts.machineWarning({ kind: 'linger', user: 'wc' }))
    expect(warning.text()).toContain('sudo loginctl enable-linger wc')

    machineEvent('machine.state', 'a', { state: 'connected', warnings: [] })
    await flushPromises()
    expect(w.find('[data-test=rail-machine-warning]').exists()).toBe(false)
  })

  it('no agent ready (V11)', async () => {
    const agent = (status: Agent['status']) => ({ ...agentOf('A1', 'claude', 'work'), status })
    const cases: [MachineView, Agent[], boolean][] = [
      [machine('a'), [], true],
      [machine('a'), [agent('not_signed_in')], true],
      [machine('a'), [agent('not_signed_in'), agent('ok')], false],
      [machine('a', { state: 'offline', reason: 'unreachable' }), [], false],
      [machine('a', { compatible: false, remoteVersion: '0.9.0' }), [], false],
    ]
    for (const [view, agents, shown] of cases) {
      closeDialog()
      await withMachines([view], {}, { a: agents })
      await mountSection('a')
      const hint = w.find('[data-test=rail-machine-no-agent]')
      expect(hint.exists(), JSON.stringify([view.state, view.compatible, agents])).toBe(shown)
      if (shown) {
        expect(hint.text()).toContain(texts.noReadyAgentOnMachine)
        await hint.get('[data-test=rail-machine-register-agent]').trigger('click')
        expect(hint.get('[data-test=rail-machine-register-agent]').text()).toBe('Register agent')
        expect([ui.dialog, ui.section]).toEqual(['settings', 'agents'])
        expect(ui.machine).toBe('a')
      }
      w.unmount()
      resetSessions()
    }
  })

  it('title, warnings, hint, then conversations (V12)', async () => {
    await withMachines([machine('a', { warnings: [{ kind: 'session_bound' }] })])
    await mountSection('a')
    const order = w
      .findAll('[data-test]')
      .map((n) => n.attributes('data-test'))
      .filter((t) =>
        ['rail-machine-row', 'rail-machine-warning', 'rail-machine-no-agent', 'conversations'].includes(t!),
      )
    expect(order).toEqual(['rail-machine-row', 'rail-machine-warning', 'rail-machine-no-agent', 'conversations'])
  })
})

describe('machines in the sidebar (PRD-33)', () => {
  async function mountWithMachines(
    path: string,
    machines: MachineView[],
    lists: Record<string, Session[]> = {},
    agents: Record<string, Agent[]> = {},
  ) {
    await withMachines(machines, lists, agents)
    await mountLayered(path)
  }
  async function mountLayered(path: string) {
    router = makeRouter(createMemoryHistory())
    await router.push(path)
    followAddress()
    w = mount(Sidebar, {
      props: { width: 280, 'onUpdate:width': (v: number) => w.setProps({ width: v }) },
      global: { plugins: [router] },
      attachTo: document.body,
    })
    await settle()
  }
  async function reload() {
    const path = router.currentRoute.value.fullPath
    w.unmount()
    await mountLayered(path)
  }
  const sectionOf = (m: string) => w.get(`[data-test=rail-machine][data-machine="${m}"]`)
  const hrefsIn = (m: string) =>
    sectionOf(m)
      .findAll('[data-test=session]')
      .map((c) => c.attributes('href'))
  const outline = () =>
    w
      .findAll('[data-test=rail-machine-name], [data-test=session]')
      .map((n) => (n.attributes('data-test') === 'session' ? n.attributes('href') : n.text()))
  const savedMachines = () => localStorage.getItem('alweice-hub-sidebar-machines')

  const APP = inRepo('/r/app', '/r/app', 'main')
  const TOOL = inRepo('/r/tool', '/r/tool', 'main')
  const NOTES = plain('/n/notes')

  it('no other machine: no machine rows (V1)', async () => {
    await mountWithMachines('/', [], { local: [sessionIn('L1', APP)] })
    expect(w.find('[data-test=rail-machine]').exists()).toBe(false)
    expect(w.find('[data-test=rail-machine-row]').exists()).toBe(false)
    expect(cardIds()).toEqual(['L1'])
    expect(projectNames()).toEqual(['app · main'])
  })

  it('machines first, each with its own conversations (V2)', async () => {
    await mountWithMachines('/', [machine('a'), machine('b')], {
      local: [sessionIn('L1', APP)],
      a: [sessionIn('A2', TOOL), sessionIn('A1', APP)],
    })
    expect(outline()).toEqual([
      'This computer',
      '/sessions/L1',
      'box-a',
      '/m/a/sessions/A2',
      '/m/a/sessions/A1',
      'box-b',
    ])
    expect(hrefsIn('local')).toEqual(['/sessions/L1'])
    expect(projectNames()).toEqual(['app · main', 'tool · main', 'app · main'])
    expect(sectionOf('b').find('[data-test=sidebar-no-sessions]').text()).toBe(
      'No conversations on this machine yet',
    )
  })

  it('each machine its own pinned section and grouping (V3)', async () => {
    await mountWithMachines('/', [machine('a')], {
      local: [
        sessionIn('L3', APP, { pinnedAt: 5 }),
        sessionIn('L2', TOOL),
        sessionIn('L1', NOTES),
      ],
      a: [sessionIn('A3', NOTES), sessionIn('A2', APP, { pinnedAt: 7 }), sessionIn('A1', TOOL)],
    })
    for (const [m, pinned, names] of [
      ['local', 'L3', ['tool · main', 'notes']],
      ['a', 'A2', ['notes', 'tool · main']],
    ] as const) {
      const section = sectionOf(m)
      const groups = section.findAll('[data-test=pinned], [data-test=project]')
      expect(groups[0]!.attributes('data-test')).toBe('pinned')
      expect(groups[0]!.findAll('[data-test=session]').map((c) => c.text())).toHaveLength(1)
      expect(groups[0]!.get('[data-test=session]').attributes('href')).toContain(pinned)
      expect(section.findAll('[data-test=project-name]').map((n) => n.text())).toEqual(names)
    }

    await sectionOf('a').get('[data-test=pinned-toggle]').trigger('click')
    expect(saved()).toEqual(['m:a:pinned'])
    expect(sectionOf('a').findAll('[data-test=session]')).toHaveLength(2)
    expect(sectionOf('local').findAll('[data-test=session]')).toHaveLength(3)

    await w.get('[data-test=view-options]').trigger('click')
    await w.get('[data-test=group-by-status]').trigger('click')
    for (const m of ['local', 'a']) {
      expect(sectionOf(m).findAll('[data-test=status-group]').length).toBeGreaterThan(0)
      expect(sectionOf(m).find('[data-test=project]').exists()).toBe(false)
    }
  })

  it('collapse a machine, kept on reload (V5, V6)', async () => {
    localStorage.removeItem('alweice-hub-sidebar-machines')
    await mountWithMachines(
      '/',
      [machine('a', { warnings: [{ kind: 'linger', user: 'wc' }] })],
      {
        local: [sessionIn('L1', APP)],
        a: [sessionIn('A2', APP, { state: 'waiting' }), sessionIn('A1', TOOL)],
      },
    )
    const a = () => sectionOf('a')
    expect(a().find('[data-test=rail-machine-warning]').exists()).toBe(true)
    expect(a().find('[data-test=rail-machine-no-agent]').exists()).toBe(true)
    expect(savedMachines()).toBeNull()

    await a().get('[data-test=rail-machine-toggle]').trigger('click')
    expect(savedMachines()).toBe('["a"]')
    for (const t of ['rail-machine-warning', 'rail-machine-no-agent', 'session', 'project']) {
      expect(a().find(`[data-test=${t}]`).exists()).toBe(false)
    }
    expect(a().get('[data-test=rail-machine-count]').text()).toBe('2')
    expect(a().get('[data-test=rail-machine-worst]').attributes('aria-label')).toBe(
      texts.statusMark.waiting,
    )
    expect(hrefsIn('local')).toEqual(['/sessions/L1'])

    await reload()
    expect(a().get('[data-test=rail-machine-toggle]').attributes('aria-expanded')).toBe('false')
    expect(a().find('[data-test=session]').exists()).toBe(false)

    await a().get('[data-test=rail-machine-toggle]').trigger('click')
    expect(savedMachines()).toBe('[]')
    expect(hrefsIn('a')).toEqual(['/m/a/sessions/A2', '/m/a/sessions/A1'])
  })

  it("a machine gone from the list loses what was kept of it", async () => {
    localStorage.setItem('alweice-hub-sidebar-machines', '["a","gone"]')
    localStorage.setItem(
      'alweice-hub-sidebar-view',
      '{"groupBy":"project","sortBy":"added","collapsed":["m:a:pj:/r/app","m:a:pj:/r/old","m:gone:pinned","pj:/r/app"]}',
    )
    await mountWithMachines('/', [machine('a')], {
      local: [sessionIn('L1', APP)],
      a: [sessionIn('A1', APP)],
    })
    expect(savedMachines()).toBe('["a"]')
    expect(saved()).toEqual(['m:a:pj:/r/app', 'pj:/r/app'])
  })

  it('an offline machine keeps its cards, greyed (V13)', async () => {
    await mountWithMachines('/', [machine('a', { state: 'offline', reason: 'unreachable' })], {
      local: [sessionIn('L1', APP)],
      a: [sessionIn('A2', APP), sessionIn('A1', TOOL)],
    })
    const cardsOfA = sectionOf('a').findAll('li')
    expect(cardsOfA).toHaveLength(2)
    expect(cardsOfA.map((c) => c.attributes('data-offline'))).toEqual(['true', 'true'])
    expect(sectionOf('local').get('li').attributes('data-offline')).toBeUndefined()
    expect(
      sectionOf('a')
        .findAll('[data-test=new-in-folder]')
        .map((b) => b.attributes('disabled')),
    ).toEqual(['', ''])

    await sectionOf('a').get('[data-test=session]').trigger('click')
    await settle()
    expect(router.currentRoute.value.fullPath).toBe('/m/a/sessions/A2')
  })

  it("a machine whose version does not match greys its cards (V9)", async () => {
    await mountWithMachines(
      '/',
      [machine('a', { compatible: false, remoteVersion: '0.9.0', remoteApi: 2 })],
      { local: [sessionIn('L1', APP)], a: [sessionIn('A1', APP)] },
    )
    expect(sectionOf('a').get('[data-test=rail-machine-incompatible]').text()).toBe(
      "Version doesn't match: this Hub 0.8.0, the machine 0.9.0",
    )
    expect(sectionOf('a').get('li').attributes('data-offline')).toBe('true')
    expect(sectionOf('a').get('[data-test=rail-machine-new]').attributes('disabled')).toBe('')
  })

  it("a machine's cards act on that machine", async () => {
    await mountWithMachines('/', [machine('a')], {
      local: [sessionIn('L1', APP)],
      a: [sessionIn('A1', APP, { agentId: 'RA', agentName: 'far' })],
    }, { a: [agentOf('RA', 'claude', 'far')] })
    const card = sectionOf('a').get('li')
    expect(card.find('[data-test=session-agent]').text()).toBe('far')
    expect(card.find('svg').exists()).toBe(true)

    answer('PUT /api/machines/a/api/sessions/A1/pin', {
      status: 200,
      body: sessionIn('A1', APP, { pinnedAt: 9 }),
    })
    await card.get('[data-test=pin-session]').trigger('click')
    await flushPromises()
    expect(puts()).toEqual([['/api/machines/a/api/sessions/A1/pin', '{"pinned":true}']])

    answer('DELETE /api/machines/a/api/sessions/A1', { status: 204 })
    await card.get('[data-test=delete-session]').trigger('click')
    await w.get('[data-test=confirm-remove-session]').trigger('click')
    await flushPromises()
    expect(calls.filter((c) => c.method === 'DELETE').map((c) => c.path)).toEqual([
      '/api/machines/a/api/sessions/A1',
    ])
    expect(sectionOf('a').find('[data-test=session]').exists()).toBe(false)
    expect(hrefsIn('local')).toEqual(['/sessions/L1'])

    await sectionOf('local').get('[data-test=new-in-folder]').trigger('click')
    expect(ui.machine).toBe('local')
  })

  it('the open conversation of a collapsed machine opens it (V16)', async () => {
    localStorage.setItem('alweice-hub-sidebar-machines', '["a"]')
    localStorage.setItem(
      'alweice-hub-sidebar-view',
      '{"groupBy":"project","sortBy":"added","collapsed":["m:a:pj:/r/app","pj:/r/app"]}',
    )
    await mountWithMachines('/m/a/sessions/S1', [machine('a')], {
      local: [sessionIn('S1', APP)],
      a: [sessionIn('S1', APP), sessionIn('S2', TOOL)],
    })
    expect(savedMachines()).toBe('[]')
    expect(saved()).toEqual(['pj:/r/app'])
    const selected = w.findAll('[aria-current=page]')
    expect(selected.map((c) => c.attributes('href'))).toEqual(['/m/a/sessions/S1'])
    expect(sectionOf('local').find('[data-test=session]').exists()).toBe(false)
  })

  it('search goes through every machine (V17)', async () => {
    await mountWithMachines('/', [machine('a'), machine('b')], {
      local: [sessionIn('L1', APP, { title: 'local work' })],
      a: [sessionIn('A1', APP, { title: 'needle here' }), sessionIn('A2', TOOL)],
      b: [sessionIn('B1', TOOL)],
    })
    await w.get('[data-test=search]').setValue('needle')
    expect(outline()).toEqual(['box-a', '/m/a/sessions/A1'])
    expect(w.find('[data-test=no-matching]').exists()).toBe(false)

    await w.get('[data-test=search]').setValue('nothing at all')
    expect(outline()).toEqual([])
    expect(w.get('[data-test=no-matching]').text()).toBe(texts.noMatching)

    await w.get('[data-test=clear-search]').trigger('click')
    expect(textsOf('rail-machine-name')).toEqual(['This computer', 'box-a', 'box-b'])
  })
})

describe('the git button of a card', () => {
  const APP = inRepo('/r/app', '/r/app', 'main')
  const gitOf = (id: string) => itemOf(id).find('[data-test=session-git]')

  it('is there while the folder is in git, as far as is known', async () => {
    await mountSidebar('/', [
      sessionIn('S1', APP),
      sessionIn('S2', { ...APP, kind: 'worktree' }),
      sessionIn('S3', { ...APP, gitError: 'fatal: bad object' }),
      sessionIn('S4', { ...APP, missing: true }),
      sessionIn('S5', plain('/w/plain')),
      sessionIn('S6', { ...plain('/w/new'), kind: 'unknown' }),
    ])
    for (const id of ['S1', 'S2', 'S3', 'S4']) {
      expect(gitOf(id).attributes('aria-label'), id).toBe('Git changes')
      expect(gitOf(id).attributes('data-tip'), id).toBe('Git changes')
      expect(gitOf(id).classes(), id).not.toContain('opacity-0')
    }
    for (const id of ['S5', 'S6']) expect(gitOf(id).exists(), id).toBe(false)
  })

  it('is reached by itself, and leaves the link of the card as it is', async () => {
    await mountSidebar('/', [sessionIn('S1', APP)])
    const git = gitOf('S1').element as HTMLElement
    expect(git.tagName).toBe('BUTTON')
    expect(git.tabIndex).toBe(0)
    expect(git.closest('a')).toBeNull()
    expect(cardOf('S1').element.nextElementSibling).toBe(git)
    const click = new MouseEvent('click', { bubbles: true, cancelable: true, ctrlKey: true })
    cardOf('S1').element.addEventListener('click', (e) => e.preventDefault())
    cardOf('S1').element.dispatchEvent(click)
    await settle()
    expect(activeTab.value).toBeNull()
  })

  describe('pressed', () => {
    const setWidth = (value: number) => {
      Object.defineProperty(window, 'innerWidth', { value, configurable: true })
      window.dispatchEvent(new Event('resize'))
    }
    const shownId = () => (activeTab.value?.kind === 'session' ? activeTab.value.id : null)
    const press = async (id: string) => {
      const card = wrapper.findAll('li').find((li) => li.find(`[href="/sessions/${id}"]`).exists())!
      await card.get('[data-test=session-git]').trigger('click')
      await settleApp()
    }
    async function start(width: number) {
      setWidth(width)
      resetRightPanel()
      const sessions = [sessionIn('S1', APP), sessionIn('S2', inRepo('/r/tool', '/r/tool', 'main'))]
      answer('GET /api/auth/state', state(true, true))
      answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
      for (const { id } of sessions) answer(`GET /api/sessions/${id}/items`, 'pending')
      answer('POST /api/files/link', { status: 200, body: { code: 'c1' } })
      const listed = { path: '/r', parent: '/', roots: ['/'], total: 0, offset: 0, entries: [], mtime: 1 }
      for (const path of ['/r/app', '/r/tool']) {
        answer(`GET /api/files/list?path=${encodeURIComponent(path)}&offset=0`, { status: 200, body: listed })
      }
      answer('POST /api/files/watch', { status: 200, body: { lease: 'L', watching: [], fallback: [] } })
      answer('POST /api/files/stat', { status: 200, body: { items: [] } })
      await open('/sessions/S1')
      await settleApp()
    }
    const changesOf = () =>
      calls.filter((c) => c.path.startsWith('/api/git/changes')).map((c) => c.path.split('folder=')[1])
    afterEach(() => {
      closeRightPanel()
      setWidth(1024)
    })

    it('on a wide screen: goes to the conversation and opens its changes', async () => {
      await start(1600)
      showRight('files')
      await press('S2')
      expect(shownId()).toBe('S2')
      expect(appRouter.currentRoute.value.path).toBe('/sessions/S2')
      expect(rightPanel.open).toBe(true)
      expect(isViewShown('git')).toBe(true)
      expect(changesOf()).toEqual([encodeURIComponent('/r/tool')])
      await press('S2')
      expect(isViewShown('git')).toBe(true)
    })

    it.each(['S1', 'S2'])('on a narrow screen: the drawer stays open at %s', async (id) => {
      await start(375)
      setDrawer(true)
      await settleApp()
      await press(id)
      expect(appRouter.currentRoute.value.path).toBe(`/sessions/${id}`)
      expect(shownId()).toBe(id)
      expect(ui.rightDrawer).toBe(true)
      expect(ui.drawer).toBe(false)
      expect(isViewShown('git')).toBe(true)
    })

    it('on a narrow screen: whatever goes elsewhere closes the drawer, as before', async () => {
      await start(375)
      await press('S2')
      openDiff('local', '/r/tool', { path: 'a.ts', from: null }, 'uncommitted')
      await settleApp()
      expect(ui.rightDrawer).toBe(false)

      await press('S2')
      expect(ui.rightDrawer).toBe(true)
      await appRouter.push('/sessions/S1')
      await settleApp()
      expect(ui.rightDrawer).toBe(false)

      setRightDrawer(true)
      await appRouter.push('/sessions/S2')
      await settleApp()
      expect(ui.rightDrawer).toBe(false)
    })
  })
})

describe('terminal cards', () => {
  const APP = inRepo('/r/app', '/r/app', 'main')
  const terminalIn = (id: string, folder: SessionFolder, over: Partial<Terminal> = {}) =>
    aTerminal(id, { cwd: folder.key, folder, ...over })
  const mountTerminals = (terminals: Terminal[], sessions: Session[] = [], path = '/') =>
    mountSidebar(path, sessions, AGENTS, terminals)
  const terminalLink = (id: string) => w.get(`[href="/terminals/${id}"]`)
  const inCard = (id: string, test: string) =>
    w
      .findAll('li')
      .find((li) => li.find(`[href="/terminals/${id}"]`).exists())!
      .find(`[data-test=${test}]`)
  const groupByStatus = (collapsed: string[] = []) =>
    localStorage.setItem(
      'alweice-hub-sidebar-view',
      JSON.stringify({ groupBy: 'status', sortBy: 'added', collapsed }),
    )
  const listed = () =>
    w
      .findAll('[data-test=session], [data-test=terminals-line], [data-test=terminal]')
      .map((n) => n.attributes('href') ?? n.text())
  const T1 = 'PATCH /api/terminals/T1'
  const bodies = () => calls.filter((c) => c.method === 'PATCH').map((c) => JSON.parse(c.body!))

  it('are below the conversations and a line, and say Terminal', async () => {
    await mountTerminals([terminalIn('T1', APP)], [sessionIn('S1', APP), sessionIn('S2', plain('/n'))])
    expect(listed()).toEqual(['/sessions/S2', '/sessions/S1', 'Terminals', '/terminals/T1'])
    expect(inCard('T1', 'terminal-title').text()).toBe('Shell T1')
    expect(inCard('T1', 'terminal-where').text()).toBe('Terminal')
    expect(w.find('[data-test=terminal-group]').exists()).toBe(false)
  })

  it('say their project and branch among the pinned and by status', async () => {
    groupByStatus()
    await mountTerminals([terminalIn('T1', APP), terminalIn('T2', APP, { pinnedAt: 5 })])
    for (const id of ['T1', 'T2']) expect(inCard(id, 'terminal-where').text()).toBe('app · main')
    expect(w.get('[data-test=pinned]').find('[href="/terminals/T2"]').exists()).toBe(true)
    const group = w.get('[data-test=terminal-group]')
    expect(group.get('[data-test=terminal-group-label]').text()).toBe('Terminals')
    expect(group.find('[href="/terminals/T1"]').exists()).toBe(true)
    expect(group.find('[data-test=terminals-line]').exists()).toBe(false)
  })

  it('show how the shell is and when it was last typed in', async () => {
    const now = Math.floor(Date.now() / 1000)
    await mountTerminals([
      terminalIn('T1', APP, { busy: true, createdAt: now - 1200, lastTypedAt: now - 180 }),
      terminalIn('T2', APP, { createdAt: now - 1200 }),
      terminalIn('T3', APP, { state: 'ended' }),
    ])
    const lights = ['T1', 'T2', 'T3'].map((id) => inCard(id, 'terminal').get('.mark').attributes('aria-label'))
    expect(lights).toEqual(['Working', 'Idle', 'Ended'])
    expect(inCard('T1', 'terminal-time').text()).toBe('3m ago')
    expect(inCard('T2', 'terminal-time').text()).toBe('20m ago')
    expect(terminalLink('T1').find('[data-test=background-count]').exists()).toBe(false)
  })

  it('open their tab, and leave other clicks to the browser', async () => {
    await mountTerminals([terminalIn('T1', APP)], [sessionIn('S1', APP)])
    const ctrl = new MouseEvent('click', { bubbles: true, cancelable: true, ctrlKey: true })
    let leftToBrowser = false
    w.element.addEventListener('click', (e: Event) => {
      leftToBrowser = !e.defaultPrevented
      e.preventDefault()
    })
    terminalLink('T1').element.dispatchEvent(ctrl)
    await settle()
    expect(leftToBrowser).toBe(true)
    expect(activeTab.value).toBeNull()

    await terminalLink('T1').trigger('click')
    await settle()
    expect(activeTab.value).toMatchObject({ kind: 'terminal', id: 'T1' })
    expect(router.currentRoute.value.path).toBe('/terminals/T1')
    expect(terminalLink('T1').attributes('aria-current')).toBe('page')
    expect(cardOf('S1').attributes('aria-current')).toBeUndefined()
  })

  it('unfold their group when they are opened', async () => {
    groupByStatus(['terminals'])
    await mountTerminals([terminalIn('T1', APP)])
    expect(listed()).toEqual([])
    await router.push('/terminals/T1')
    await settle()
    expect(listed()).toEqual(['/terminals/T1'])
    expect(saved()).toEqual([])
  })

  it('are renamed and pinned', async () => {
    await mountTerminals([terminalIn('T1', APP)])
    answer(T1, { status: 200, body: terminalIn('T1', APP, { name: 'Dev server' }) })
    await inCard('T1', 'rename-terminal').trigger('click')
    const field = inCard('T1', 'rename-input')
    expect((field.element as HTMLInputElement).value).toBe('Shell T1')
    await field.setValue('Dev server')
    await field.trigger('keydown', { key: 'Enter' })
    await settle()
    await inCard('T1', 'pin-terminal').trigger('click')
    await settle()
    expect(bodies()).toEqual([{ name: 'Dev server' }, { pinned: true }])

    answer(T1, error(404, 'TERMINAL_NOT_FOUND', 'That terminal no longer exists.'))
    await inCard('T1', 'pin-terminal').trigger('click')
    await settle()
    expect(inCard('T1', 'pin-error').text()).toBe('That terminal no longer exists.')
  })

  it('alone in a list, there is no word about missing conversations', async () => {
    await mountTerminals([terminalIn('T1', APP)])
    expect(w.find('[data-test=sidebar-no-sessions]').exists()).toBe(false)
    await byTest('search').setValue('nothing')
    expect(w.find('[data-test=no-matching]').exists()).toBe(true)
    await byTest('search').setValue('shell t1')
    expect(listed()).toEqual(['Terminals', '/terminals/T1'])
  })

  it('stay, and stay folded, while their machine connects again', async () => {
    const terminals = [terminalIn('T1', plain('/only'))]
    const folded = ['m:a:pj:/only']
    localStorage.setItem(
      'alweice-hub-sidebar-view',
      JSON.stringify({ groupBy: 'project', sortBy: 'added', collapsed: folded }),
    )
    answer('GET /api/machines/a/api/terminals', { status: 200, body: { terminals, offline: true } })
    await withMachines([machine('a', { state: 'offline', reason: 'unreachable', features: [] })])
    router = makeRouter(createMemoryHistory())
    await router.push('/')
    w = mount(Sidebar, { props: { width: 280 }, global: { plugins: [router] } })
    await settle()
    for (const state of ['connecting', 'offline'] as const) {
      machineEvent('machine.state', 'a', { state })
      await settle()
      expect(projectNames(), state).toEqual(['only'])
      expect(saved(), state).toEqual(folded)
    }
  })

  describe('ended with ×', () => {
    const END = 'DELETE /api/terminals/T1'
    const FORCE = `${END}?force=1`
    const busy = (...programs: string[]) => ({
      status: 409,
      body: { error: { code: 'TERMINAL_BUSY', message: 'Busy.', programs } },
    })
    const question = () => w.find('[data-test=end-terminal]')
    const pressEnd = async () => {
      await inCard('T1', 'delete-terminal').trigger('click')
      await settle()
    }
    const pressYes = async () => {
      await byTest('end-terminal-yes').trigger('click')
      await settle()
    }
    const deletes = () =>
      calls.filter((c) => c.method === 'DELETE').map((c) => `${c.method} ${c.path}`)
    const askFirst = async () => {
      await mountTerminals([terminalIn('T1', APP, { busy: true })])
      answer(END, busy('node.exe', 'vim', 'node.exe', 'node.exe'))
      await pressEnd()
    }

    it.each([
      ['nothing runs in it', { status: 204 }],
      ['it was gone', error(404, 'TERMINAL_NOT_FOUND', 'That terminal no longer exists.')],
    ])('goes at once when %s', async (_name, reply) => {
      await mountTerminals([terminalIn('T1', APP)])
      expect(inCard('T1', 'delete-terminal').attributes('data-tip')).toBe('End Shell T1')
      answer(END, reply)
      await pressEnd()
      expect(listed()).toEqual([])
      expect(question().exists()).toBe(false)
      expect(deletes()).toEqual([END])
    })

    it('asks when programs run in it, and Cancel leaves them', async () => {
      await askFirst()
      expect(question().get('h2').text()).toBe('Shell T1 is still running')
      expect(question().findAll('li').map((li) => li.text())).toEqual(['node.exe × 3', 'vim'])
      const cancel = question().findAll('button').find((b) => b.text() === 'Cancel')!
      await cancel.trigger('click')
      expect(question().exists()).toBe(false)
      expect(listed()).toEqual(['Terminals', '/terminals/T1'])
      expect(deletes()).toEqual([END])
    })

    it('ends the programs once told to, or says there why it cannot', async () => {
      await askFirst()
      answer(FORCE, error(500, 'TERMINAL_END_FAILED', "Couldn't end: vim."), { status: 204 })
      await pressYes()
      expect(byTest('end-terminal-error').text()).toBe("Couldn't end: vim.")
      expect(listed()).toEqual(['Terminals', '/terminals/T1'])
      await pressYes()
      expect(question().exists()).toBe(false)
      expect(listed()).toEqual([])
      expect(deletes()).toEqual([END, FORCE, FORCE])
    })

    it('stops asking when the terminal goes meanwhile', async () => {
      await askFirst()
      answer('GET /api/terminals', { status: 200, body: { terminals: [] } })
      await readTerminals('local')
      await settle()
      expect(question().exists()).toBe(false)
    })

    it('stays, greyed, on a machine that is offline and says why', async () => {
      const terminals = [terminalIn('T1', APP)]
      answer('GET /api/machines/a/api/terminals', { status: 200, body: { terminals, offline: true } })
      await withMachines([machine('a', { state: 'offline', reason: 'unreachable' })])
      router = makeRouter(createMemoryHistory())
      await router.push('/')
      w = mount(Sidebar, { props: { width: 280 }, global: { plugins: [router] } })
      await settle()
      const card = () => w.findAll('li').find((li) => li.find('[data-test=terminal]').exists())!
      expect(card().attributes('data-offline')).toBeDefined()
      const offline = error(503, 'MACHINE_OFFLINE', 'box-a is offline.')
      answer('DELETE /api/machines/a/api/terminals/T1', offline)
      await card().get('[data-test=delete-terminal]').trigger('click')
      await settle()
      expect(card().get('[data-test=close-error]').text()).toBe('box-a is offline.')
    })
  })
})

describe('the first time the sidebar is drawn', () => {
  const listOfSchedules = { status: 200, body: { schedules: [aSchedule('A')], seq: 1 } }
  const has = (name: string) => wrapper.find(`[data-test=${name}]`).exists()
  const openApp = async (schedules: Parameters<typeof answer>[1]) => {
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', okList([sessionOf('S1')]))
    answer('GET /api/schedules', schedules)
    await open('/')
  }

  it('waits for the conversations and the schedules', async () => {
    const schedules = later()
    await openApp(schedules.reply)
    expect([has('sessions-loading'), has('session')]).toEqual([true, false])
    schedules.give(listOfSchedules)
    await settleApp()
    expect([has('sessions-loading'), has('session'), has('schedules-toggle')]).toEqual([
      false,
      true,
      true,
    ])
  })

  it('shows the conversations when the schedules could not be read', async () => {
    await openApp(error(500, 'INTERNAL', 'Broken.'))
    expect([has('sessions-loading'), has('session')]).toEqual([false, true])
  })

  it('goes on showing them while the schedules are read again', async () => {
    await openApp(error(500, 'INTERNAL', 'Broken.'))
    answer('GET /api/schedules', 'pending')
    lastSocket().serverSend({
      machine: 'local',
      seq: 2,
      type: 'schedule.changed',
      session: null,
      data: aSchedule('A'),
    })
    await settleApp()
    expect([has('sessions-loading'), has('session')]).toEqual([false, true])
  })
})
