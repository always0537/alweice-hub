import { describe, expect, it } from 'vitest'
import type { MachineView, Session } from '../src/api'
import { texts } from '../src/texts'
import {
  answer,
  calls,
  error,
  lastSocket,
  later,
  open,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

const ok = (body: unknown) => ({ status: 200, body })
const DONE = ok({ failed: [] })
const BOX: MachineView = {
  id: 'm1',
  name: 'dev-box',
  target: 'wc@box',
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.8.0',
  remoteApi: 2,
}
const agentOf = (id: string, name: string) => ({
  id,
  name,
  kind: 'claude',
  kindName: 'Claude Code',
  isDefaultDir: true,
  dirPath: `/h/.${name}`,
  status: 'ok',
  hint: null,
})
const AGENTS = [agentOf('A1', 'work'), agentOf('A2', 'job')]
const under = (session: string) => ({
  lead: { session, hub: 'H1', title: 'Old title', machine: 'OLD-NAME' },
})
const local = (id: string) => ({ machine: 'local', id })

const LEAD = sessionOf('L1', { title: 'Ship v1', state: 'running' })
const OTHER = sessionOf('L2', { title: 'Clean up' })
const WORKER = sessionOf('W1', { title: 'Fix tests', state: 'running', ...under('L1') })
const WORKING = sessionOf('W2', {
  title: 'Write docs',
  state: 'running',
  turnRunning: true,
  agentId: 'A2',
  ...under('L1'),
})
const FAR_LEAD = sessionOf('L3', { title: 'Far away', cwd: '/far' })
const FAR_WORKER = sessionOf('W3', { title: 'Far worker', ...under('L3') })

const TEAM = [LEAD, OTHER, WORKER, WORKING]

async function openAt(id: string, sessions: Session[] = TEAM, features = ['session-teams']) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/hub', ok({ api: 1, version: '0.9.0', pid: 1, features, hubId: 'H1' }))
  answer('GET /api/machines', ok({ machines: [BOX], configHosts: [] }))
  answer('GET /api/agents', ok({ agents: AGENTS, defaultAgentId: null }))
  answer('GET /api/machines/m1/api/agents', ok({ agents: AGENTS }))
  answer('GET /api/sessions', ok({ sessions, seq: 0, run: 'R' }))
  const far = { sessions: [FAR_LEAD, FAR_WORKER], seq: 0, run: 'R1' }
  answer('GET /api/machines/m1/api/sessions', ok(far))
  const view = {
    items: [{ type: 'user', text: 'hi' }],
    unavailable: false,
    session: sessions.find((s) => s.id === id),
    pending: [],
    queued: [],
    turnRunning: false,
    seq: 0,
    model: null,
    mode: null,
    models: [],
    modes: [],
  }
  answer(`GET /api/sessions/${id}/items`, ok(view))
  await open(`/sessions/${id}`)
  lastSocket().serverOpen()
  const machines = { m1: 'R1' }
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines },
  })
  await settle()
}

const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
const allText = (name: string) => wrapper.findAll(`[data-test=${name}]`).map((n) => n.text())
const isThere = (name: string) => byTest(name).exists()
async function press(name: string) {
  await wrapper.get(`[data-test=${name}]`).trigger('click')
  await settle()
}
const sent = (path: string) =>
  calls.filter((c) => c.path === path).map((c) => JSON.parse(c.body!) as unknown)
const changes = () => calls.filter((c) => c.method !== 'GET' && c.path.startsWith('/api/teams/'))
const pickLead = (title: string) =>
  wrapper
    .findAll('[data-test=lead-option]')
    .find((o) => o.get('[data-test=lead-title]').text() === title)!
    .trigger('click')
    .then(settle)

describe('the menu', () => {
  const ITEMS = ['move-to-team', 'remove-from-team', 'end-team']
  const itemsOf = async (id: string, sessions?: Session[]) => {
    await openAt(id, sessions)
    await press('more')
    const shown = ITEMS.filter(isThere)
    wrapper.unmount()
    return shown
  }

  it('has what each conversation can do, also once it ended (V1)', async () => {
    const ended = (s: Session): Session => ({ ...s, state: 'ended', owner: null })
    for (const sessions of [TEAM, TEAM.map(ended)]) {
      expect(await itemsOf('L2', sessions)).toEqual(['move-to-team'])
      expect(await itemsOf('W1', sessions)).toEqual(['move-to-team', 'remove-from-team'])
      expect(await itemsOf('L1', sessions)).toEqual(['move-to-team', 'end-team'])
    }
  })

  it("has them in another Hub's conversation, and for a lead whose workers are not in sight", async () => {
    const away = { session: 'W9', hub: 'H9', title: 'Away', machine: 'laptop' }
    const theirs = {
      ...OTHER,
      state: 'running' as const,
      owner: 'b'.repeat(64),
      team: { hub: 'H9', held: false, elsewhere: [away] },
    }
    expect(await itemsOf('L2', [theirs])).toEqual(['move-to-team', 'end-team'])
  })

  it('has none of them on a Hub without teams', async () => {
    await openAt('L1', TEAM, [])
    await press('more')
    expect(ITEMS.filter(isThere)).toEqual([])
  })

  it('lists the leads it can go to, wherever they are, and finds them (V2)', async () => {
    await openAt('W1')
    await press('more')
    await press('move-to-team')
    expect(allText('lead-title').sort()).toEqual(['Clean up', 'Far away'])
    expect(allText('lead-machine')).toEqual(['dev-box'])
    await wrapper.get('[data-test=lead-search]').setValue('FAR')
    expect(allText('lead-title')).toEqual(['Far away'])
    await wrapper.get('[data-test=lead-search]').setValue('nothing like it')
    expect(allText('lead-title')).toEqual([])
    expect(byTest('no-lead-found').text()).toBe('No matching conversations')
  })

  it('does not list the conversation itself (V2)', async () => {
    await openAt('L2')
    await press('more')
    await press('move-to-team')
    expect(allText('lead-title').sort()).toEqual(['Far away', 'Ship v1'])
  })

  it('says so when there is no other lead', async () => {
    await openAt('L1', [LEAD])
    lastSocket().serverSend({
      machine: 'm1',
      seq: 1,
      type: 'session.removed',
      session: 'L3',
      data: {},
    })
    await press('more')
    await press('move-to-team')
    expect(byTest('no-other-lead').text()).toBe('No other conversation to move it to.')
  })

  it('moves one conversation in or out without asking (V3)', async () => {
    answer('POST /api/teams/move', DONE)
    await openAt('W1')
    await press('more')
    await press('move-to-team')
    await pickLead('Far away')
    expect(isThere('team-task')).toBe(false)
    await press('more')
    await press('remove-from-team')
    expect(isThere('team-task')).toBe(false)
    expect(sent('/api/teams/move')).toEqual([
      { session: local('W1'), to: { machine: 'm1', id: 'L3' } },
      { session: local('W1'), to: null },
    ])
  })

  it('asks before it moves a lead with its workers (V4)', async () => {
    answer('POST /api/teams/move', DONE)
    await openAt('L1')
    const choose = async () => {
      await press('more')
      await press('move-to-team')
      await pickLead('Clean up')
    }
    await choose()
    expect(byTest('move-team-text').text()).toBe(
      'Move 3 conversations to the team of "Clean up"? "Ship v1" and its 2 workers all become workers there.',
    )
    await press('team-cancel')
    expect(isThere('team-task')).toBe(false)
    expect(changes()).toEqual([])

    await choose()
    await press('confirm-move-team')
    expect(sent('/api/teams/move')).toEqual([{ session: local('L1'), to: local('L2') }])
    expect(isThere('team-task')).toBe(false)
  })

  it('says why it was refused, and can be tried again (V5)', async () => {
    const why = '"Fix tests" is on dev-box, which is offline.'
    answer('POST /api/teams/move', error(409, 'CANT_CHANGE_TEAM', why), DONE)
    await openAt('W1')
    await press('more')
    await press('remove-from-team')
    expect(allText('team-problem')).toEqual([why])
    expect(isThere('try-again-text')).toBe(false)
    await press('team-again')
    expect(isThere('team-task')).toBe(false)
    expect(sent('/api/teams/move')).toHaveLength(2)
  })

  it('names those that failed, and goes on when tried again (V5)', async () => {
    const failed = [
      { session: local('W1'), title: 'Fix tests', message: 'It did not answer.' },
      { session: local('L1'), title: '', message: 'Its workers have to be moved first.' },
    ]
    answer('POST /api/teams/move', ok({ failed }), DONE)
    await openAt('L1')
    await press('more')
    await press('move-to-team')
    await pickLead('Clean up')
    await press('confirm-move-team')
    expect(allText('team-problem')).toEqual([
      'Couldn\'t move "Fix tests": It did not answer.',
      'Couldn\'t move "New conversation": Its workers have to be moved first.',
    ])
    expect(byTest('try-again-text').text()).toBe('Try again to finish the rest.')
    await press('team-again')
    const move = { session: local('L1'), to: local('L2') }
    expect(sent('/api/teams/move')).toEqual([move, move])
    expect(isThere('team-task')).toBe(false)
  })

  it('leaves no answer to the page that says the Hub is not reached (V5)', async () => {
    answer('POST /api/teams/move', 'network-error')
    await openAt('W1')
    await press('more')
    await press('remove-from-team')
    expect(isThere('team-task')).toBe(false)
    expect(byTest('unreachable').text()).toContain(texts.unreachable)
  })

  it('ends a team at once, also one whose lead has ended (V6)', async () => {
    answer('POST /api/teams/end', DONE)
    await openAt('L1')
    await press('more')
    await press('end-team')
    expect(sent('/api/teams/end')).toEqual([{ lead: local('L1') }])
    wrapper.unmount()

    await openAt('L1', [{ ...LEAD, state: 'ended', owner: null }, WORKING])
    const failed = [{ session: local('W2'), title: 'Write docs', message: 'It did not answer.' }]
    answer('POST /api/teams/end', ok({ failed }))
    await press('more')
    await press('end-team')
    expect(sent('/api/teams/end')).toHaveLength(2)
    expect(allText('team-problem')).toEqual(['Couldn\'t end "Write docs": It did not answer.'])
  })

  it('sends a change once while it goes on', async () => {
    const moved = later()
    answer('POST /api/teams/move', moved.reply)
    await openAt('W1')
    for (let i = 0; i < 2; i++) {
      await press('more')
      await press('remove-from-team')
    }
    expect(sent('/api/teams/move')).toHaveLength(1)
    moved.give(DONE)
    await settle()
    await press('more')
    await press('remove-from-team')
    expect(sent('/api/teams/move')).toHaveLength(2)
  })

  it('goes by the keyboard, and gives the focus back (V17)', async () => {
    answer('POST /api/teams/move', DONE)
    await openAt('L1')
    await press('more')
    await press('move-to-team')
    const search = wrapper.get('[data-test=lead-search]')
    expect(document.activeElement).toBe(search.element)
    const isActive = () =>
      wrapper.get('[data-test=lead-option][aria-selected=true] [data-test=lead-title]').text()
    const first = isActive()
    await search.trigger('keydown', { key: 'ArrowDown' })
    const second = isActive()
    expect([first, second].sort()).toEqual(['Clean up', 'Far away'])
    await search.trigger('keydown', { key: 'ArrowUp' })
    expect(isActive()).toBe(first)
    await search.trigger('keydown', { key: 'Enter' })
    await settle()
    expect(document.activeElement).toBe(byTest('team-cancel').element)
    await wrapper.get('dialog').trigger('cancel')
    await settle()
    expect(isThere('team-task')).toBe(false)
    expect(document.activeElement).toBe(byTest('more').element)
    expect(changes()).toEqual([])
  })
})
