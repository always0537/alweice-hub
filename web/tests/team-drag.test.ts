import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { CONVERSATION_TYPE } from '../src/conversationDrag'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import {
  answer,
  calls,
  lastSocket,
  open,
  sessionOf,
  setTouchPrimary,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { Carried, DRAGGED, fire } from './tree-helpers'

useFakeCore()

beforeEach(resetRightPanel)
afterEach(closeRightPanel)

const ok = (body: unknown) => ({ status: 200, body })
const under = (session: string) => ({
  lead: { session, hub: 'H1', title: 'Old title', machine: 'OLD-NAME' },
})
const SESSIONS = [
  sessionOf('L1', { title: 'Ship v1' }),
  sessionOf('W1', { title: 'Fix tests', ...under('L1') }),
  sessionOf('L2', { title: 'Clean up' }),
  sessionOf('W2', { title: 'Old texts', ...under('L2') }),
  sessionOf('N1', { title: 'Look at the logs' }),
]

async function openSidebar(features = ['session-teams'], sessions = SESSIONS) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/hub', ok({ api: 1, version: '0.9.0', pid: 1, features, hubId: 'H1' }))
  answer('GET /api/sessions', ok({ sessions, seq: 0, run: 'R' }))
  answer('POST /api/teams/move', ok({ failed: [] }))
  await open('/')
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R' },
  })
  await settle()
}

const cardOf = (id: string) => wrapper.get(`[data-test=session][href="/sessions/${id}"]`)
const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
const marked = () =>
  wrapper.findAll('[data-drop]').map((n) => n.get('[data-test=session-title]').text())
const moves = () =>
  calls
    .filter((c) => c.path === '/api/teams/move')
    .map((c) => {
      const { session, to } = JSON.parse(c.body!)
      return [session.id, to?.id ?? null]
    })

async function pick(id: string) {
  const carried = new Carried()
  fire(cardOf(id).element, 'dragstart', carried)
  await settle()
  return carried
}

async function over(target: Element, carried: Carried) {
  const isTaken = fire(target, 'dragover', carried).defaultPrevented
  await settle()
  return isTaken
}

async function dragTo(id: string, target: () => Element) {
  const carried = await pick(id)
  const isTaken = await over(target(), carried)
  if (isTaken) fire(target(), 'drop', carried)
  fire(cardOf(id).element, 'dragend', carried)
  await settle()
  return isTaken
}

describe('dragging a conversation', () => {
  it('onto a lead or one of its workers moves it into that team (V7)', async () => {
    await openSidebar()
    await dragTo('N1', () => cardOf('L1').element)
    await dragTo('N1', () => cardOf('W1').element)
    await dragTo('W2', () => cardOf('L1').element)
    expect(moves()).toEqual([
      ['N1', 'L1'],
      ['N1', 'L1'],
      ['W2', 'L1'],
    ])
    expect(byTest('team-task').exists()).toBe(false)
  })

  it('shows which team it would go to', async () => {
    await openSidebar()
    const carried = await pick('N1')
    await over(cardOf('W2').element, carried)
    expect(marked()).toEqual(['Clean up'])
    await over(cardOf('L1').element, carried)
    expect(marked()).toEqual(['Ship v1'])
    await over(byTest('settings').element, carried)
    expect(marked()).toEqual([])
  })

  it('out of its team removes it from there (V7)', async () => {
    await openSidebar()
    expect(byTest('drop-out-of-team').exists()).toBe(false)
    await pick('N1')
    expect(byTest('drop-out-of-team').exists()).toBe(false)
    await dragTo('W1', () => byTest('drop-out-of-team').element)
    expect(moves()).toEqual([['W1', null]])
    expect(byTest('drop-out-of-team').exists()).toBe(false)
  })

  it('works for a worker whose lead is not listed, with nothing more said', async () => {
    const lost = sessionOf('W3', { title: 'Left alone', ...under('L9') })
    await openSidebar(['session-teams'], [...SESSIONS, lost])
    await dragTo('W3', () => byTest('drop-out-of-team').element)
    await dragTo('W3', () => cardOf('L1').element)
    expect(moves()).toEqual([
      ['W3', null],
      ['W3', 'L1'],
    ])
    expect(byTest('team-task').exists()).toBe(false)
    expect(byTest('toast').exists()).toBe(false)
  })

  it('onto itself, its own lead or an empty place changes nothing (V7)', async () => {
    await openSidebar()
    const empty = () => byTest('settings').element
    expect(await dragTo('L1', () => cardOf('L1').element)).toBe(false)
    expect(await dragTo('L1', () => cardOf('W1').element)).toBe(false)
    expect(await dragTo('W1', () => cardOf('W1').element)).toBe(false)
    expect(await dragTo('W1', () => cardOf('L1').element)).toBe(false)
    expect(await dragTo('W1', empty)).toBe(false)
    expect(moves()).toEqual([])
  })

  it('stopped with Escape, or its card gone, changes nothing (V7)', async () => {
    await openSidebar()
    const carried = await pick('W1')
    await over(cardOf('L2').element, carried)
    fire(cardOf('W1').element, 'dragend', carried)
    fire(cardOf('L2').element, 'drop', carried)
    await settle()
    expect(marked()).toEqual([])

    const again = await pick('W1')
    await over(cardOf('L2').element, again)
    window.dispatchEvent(new Event('pointermove'))
    fire(cardOf('L2').element, 'drop', again)
    await settle()
    expect(marked()).toEqual([])
    expect(byTest('drop-out-of-team').exists()).toBe(false)
    expect(moves()).toEqual([])
  })

  it('that leads workers asks first (V8)', async () => {
    await openSidebar()
    await dragTo('L1', () => cardOf('W2').element)
    expect(byTest('move-team-text').text()).toBe(
      'Move 2 conversations to the team of "Clean up"? "Ship v1" and its worker both become workers there.',
    )
    expect(moves()).toEqual([])
    await wrapper.get('[data-test=confirm-move-team]').trigger('click')
    await settle()
    expect(moves()).toEqual([['L1', 'L2']])
  })

  it('carries only the machine and the id, and only this window reads where it is from', async () => {
    await openSidebar()
    const carried = await pick('W1')
    expect(carried.types).toEqual([CONVERSATION_TYPE])
    expect(JSON.parse(carried.getData(CONVERSATION_TYPE))).toEqual({ machine: 'local', id: 'W1' })
    carried.setData(CONVERSATION_TYPE, JSON.stringify({ machine: 'local', id: 'N1' }))
    fire(cardOf('L2').element, 'drop', carried)
    await settle()
    expect(moves()).toEqual([['W1', 'L2']])

    const fromElsewhere = new Carried()
    fromElsewhere.setData(CONVERSATION_TYPE, JSON.stringify({ machine: 'local', id: 'W1' }))
    expect(await over(cardOf('L2').element, fromElsewhere)).toBe(false)
    fire(cardOf('L2').element, 'drop', fromElsewhere)
    await settle()
    expect(moves()).toHaveLength(1)
  })

  it('is not there on a touch screen or on a Hub without teams (V9)', async () => {
    setTouchPrimary(true)
    await openSidebar()
    expect(cardOf('W1').attributes('draggable')).toBe('false')
    const carried = await pick('W1')
    expect(carried.types).toEqual([])
    expect(await over(cardOf('L2').element, carried)).toBe(false)
    wrapper.unmount()

    setTouchPrimary(false)
    await openSidebar([])
    expect(cardOf('W1').attributes('draggable')).toBeUndefined()
    expect((await pick('W1')).types).toEqual([])
  })

  it('leaves files dragged over the sidebar alone (V9)', async () => {
    await openSidebar()
    for (const type of ['Files', DRAGGED]) {
      const files = new Carried()
      files.setData(type, JSON.stringify({ machine: 'local', paths: ['/w/a.txt'] }))
      expect(await over(cardOf('L1').element, files)).toBe(false)
      expect(marked()).toEqual([])
      expect(fire(cardOf('L1').element, 'drop', files).defaultPrevented).toBe(false)
    }
    expect(moves()).toEqual([])
  })

  it('is not taken for files by the conversation it is dropped on', async () => {
    const view = {
      items: [],
      unavailable: false,
      session: SESSIONS[4],
      pending: [],
      queued: [],
      turnRunning: false,
      seq: 0,
      model: null,
      mode: null,
      models: [],
      modes: [],
    }
    answer('GET /api/sessions/N1/items', ok(view))
    await openSidebar()
    await cardOf('N1').trigger('click')
    await settle()
    const carried = await pick('W1')
    await over(wrapper.get('[data-test=part-area]').element, carried)
    expect(byTest('drop-pictures').exists()).toBe(false)
    expect(moves()).toEqual([])
  })
})
