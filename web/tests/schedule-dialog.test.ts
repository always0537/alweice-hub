import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Agent, Schedule, ScheduleRun, Session } from '../src/api'
import { closeDialog, openSchedule, ui } from '../src/ui'
import { activeTab } from '../src/workspace/tabs'
import {
  answer,
  aSchedule,
  calls,
  error,
  lastSocket,
  open,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

const NOW = new Date(2027, 0, 5, 12, 0)
const secondsAt = (day: number, hour: number) => new Date(2027, 0, day, hour).getTime() / 1000

beforeEach(() => vi.useFakeTimers({ toFake: ['Date'], now: NOW }))
afterEach(() => {
  vi.useRealTimers()
  closeDialog()
})

const AGENT: Agent = {
  id: 'A1',
  name: 'main account',
  kind: 'claude',
  kindName: 'Claude Code',
  isDefaultDir: true,
  dirPath: '/h/.claude',
  status: 'ok',
  hint: null,
}

interface Given {
  sessions?: Session[]
  agents?: Agent[]
}

async function show(schedules: Schedule[], { sessions = [], agents = [] }: Given = {}) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents } })
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 1, run: 'R' } })
  answer('GET /api/schedules', { status: 200, body: { schedules, seq: 1 } })
  await open('/')
  lastSocket().serverOpen()
  await send('hello', 0, { run: 'R' })
}

async function send(type: string, seq: number, data: object) {
  lastSocket().serverSend({ machine: 'local', seq, type, session: null, data })
  await settle()
}

async function opened(over: Partial<Schedule> = {}, given: Given = {}) {
  await show([aSchedule('A', over)], given)
  openSchedule('A')
  await settle()
}

const find = (name: string) => wrapper.find(`[data-test=${name}]`)
const text = (name: string) => wrapper.get(`[data-test=${name}]`).text()
const linesOf = (name: string) =>
  wrapper
    .get(`[data-test=${name}]`)
    .findAll('p, code, button')
    .map((n) => n.text())
const click = async (name: string) => {
  await wrapper.get(`[data-test=${name}]`).trigger('click')
  await settle()
}
const sent = () =>
  calls.filter((c) => c.method !== 'GET' && c.path.startsWith('/api/schedules')).map((c) => `${c.method} ${c.path}`)
const aRun = (over: Partial<ScheduleRun> = {}): ScheduleRun => ({
  at: secondsAt(4, 7),
  late: false,
  state: 'done',
  why: null,
  session: null,
  ...over,
})

describe('what a schedule is', () => {
  it('one without a script', async () => {
    await opened({ name: 'Daily work', nextAt: secondsAt(11, 8), model: 'opus' })
    expect(wrapper.get('[data-test=schedule-dialog] h2').text()).toBe('Daily work')
    expect(linesOf('schedule-when')).toEqual(['Every day 07:00', 'Next: Mon 08:00'])
    expect(linesOf('schedule-for')).toEqual(['/w', 'work · opus'])
    expect(text('schedule-task')).toBe('Run the daily-work skill.')
    expect(text('schedule-run')).toBe('Not yet')
    expect(find('schedule-script').exists()).toBe(false)
    expect(find('schedule-check').exists()).toBe(false)
  })

  it('one with a script shows its whole command', async () => {
    const script = ['uv', 'run', 'F:\\checks\\new mail.py', '--since=yesterday']
    await opened({ script, lastCheck: null })
    expect(linesOf('schedule-script')).toEqual([...script, 'Stops after 5 minutes'])
    expect(text('schedule-check')).toBe('Not yet')
  })

  it('only these can be done with it', async () => {
    await opened({ lastRun: aRun() })
    const buttons = wrapper.get('[data-test=schedule-dialog]').findAll('button')
    expect(buttons.map((b) => b.attributes('aria-label') ?? b.text())).toEqual([
      'Close',
      'Delete',
      'Pause',
      'Run now',
    ])
  })

  it.each([
    ['script', 'Running its script'],
    ['quota', 'Waiting for the usage limit to reset'],
    ['update', 'Waiting for the update'],
    ['offline', 'Waiting for the machine'],
  ] as const)('what it does now: %s', async (now, words) => {
    await opened({ now })
    expect(text('schedule-now')).toBe(words)
  })

  it.each([
    [{ why: null }, ['Every day 07:00', 'Paused']],
    [{ why: 'The folder is gone: F:\\x' }, ['Every day 07:00', 'Paused', 'The folder is gone: F:\\x']],
  ])('paused: %o', async (paused, lines) => {
    await opened({ paused, nextAt: null })
    expect(linesOf('schedule-when')).toEqual(lines)
    expect(text('schedule-pause')).toBe('Resume')
  })

  it.each([
    ['nothing', null, ['10:00 · Nothing to do']],
    ['work', null, ['10:00 · Found work']],
    ['failed', 'It ended with 1.', ['10:00 · Failed', 'It ended with 1.']],
  ] as const)('the last check: %s', async (checked, why, lines) => {
    await opened({ script: ['x'], lastCheck: { at: secondsAt(5, 10), state: checked, why } })
    expect(linesOf('schedule-check')).toEqual(lines)
  })

  it.each<[Partial<ScheduleRun>, string[]]>([
    [{ state: 'started' }, ['Jan 4 07:00 · Started']],
    [{ state: 'done', late: true }, ['Jan 4 07:00 · Done · late']],
    [{ state: 'done', why: 'Two reviews are answered.' }, ['Jan 4 07:00 · Done', 'Two reviews are answered.']],
    [{ state: 'nothing', why: 'No mail.' }, ['Jan 4 07:00 · Nothing to do', 'No mail.']],
    [{ state: 'failed', why: 'No quota.' }, ['Jan 4 07:00 · Failed', 'No quota.']],
    [{ state: 'not_run', why: 'Offline.' }, ['Jan 4 07:00 · Not run', 'Offline.']],
  ])('the last run: %o', async (run, lines) => {
    await opened({ lastRun: aRun(run) })
    expect(linesOf('schedule-run')).toEqual(lines)
  })

  it('its agent has the name it has now', async () => {
    await opened({}, { agents: [AGENT] })
    expect(linesOf('schedule-for')).toEqual(['/w', 'main account'])
  })

  it.each([
    ['its agent is gone', {}, ['/w', 'work']],
    [
      'its machine has no list of agents',
      { machine: 'm1', machineName: 'box' },
      ['/w', 'work · box'],
    ],
  ])('its agent has the name it had when %s', async (_, over, lines) => {
    await opened(over, { agents: [{ ...AGENT, id: 'A2' }] })
    expect(linesOf('schedule-for')).toEqual(lines)
  })

  it('words from outside are only text', async () => {
    const words = '<b>bold</b> **stars** [a](http://x)'
    await opened({ name: words, task: words, script: [words], lastRun: aRun({ why: words }) })
    const dialog = wrapper.get('[data-test=schedule-dialog]')
    expect(dialog.find('b, strong, a').exists()).toBe(false)
    expect(dialog.get('h2').text()).toBe(words)
    for (const part of ['schedule-task', 'schedule-script-part']) expect(text(part)).toBe(words)
    expect(linesOf('schedule-run')[1]).toBe(words)
  })
})

describe('its conversations', () => {
  const S1 = sessionOf('S1', { title: 'Morning talk' })

  beforeEach(() => {
    answer('GET /api/sessions/S1/items', 'pending')
  })

  it('the last run opens its conversation', async () => {
    await opened({ lastRun: aRun({ session: 'S1' }) }, { sessions: [S1] })
    await click('schedule-run-open')
    expect(activeTab.value).toMatchObject({ kind: 'session', id: 'S1' })
    expect(find('schedule-dialog').exists()).toBe(false)
  })

  it('a run whose conversation is gone cannot be opened', async () => {
    await opened({ lastRun: aRun({ session: 'gone' }) }, { sessions: [S1] })
    expect(text('schedule-run')).toBe('Jan 4 07:00 · Done')
    expect(find('schedule-run-open').exists()).toBe(false)
  })

  it('the one it works in opens, and its other schedules are switched to', async () => {
    const schedules = [
      aSchedule('A', { session: 'S1', name: 'One', nextAt: secondsAt(5, 18) }),
      aSchedule('B', { session: 'S1', name: 'Two', nextAt: secondsAt(5, 19) }),
    ]
    await show(schedules, { sessions: [S1] })
    await click('session-clock')
    expect(text('schedule-other')).toBe('Two19:00')
    await click('schedule-other')
    expect(wrapper.get('[data-test=schedule-dialog] h2').text()).toBe('Two')
    expect(text('schedule-other')).toBe('One18:00')
    expect(text('schedule-target')).toBe('Morning talk')
    await click('schedule-target')
    expect(activeTab.value).toMatchObject({ kind: 'session', id: 'S1' })
  })

  it('says so when the one it works in is gone', async () => {
    await opened({ session: 'gone' })
    expect(linesOf('schedule-for')).toEqual(['A conversation that was removed'])
  })

  it('says so when the machine of the one it works in is gone', async () => {
    await opened({ session: 'S1', machine: 'm1', machineName: 'box' })
    expect(linesOf('schedule-for')).toEqual(['A conversation that was removed', 'box'])
  })

  it('does not say so while it does not know the machines', async () => {
    answer('GET /api/machines', error(409, 'BUSY', 'Busy.'))
    await opened({ session: 'S1', machine: 'm1', machineName: 'box' })
    expect(linesOf('schedule-for')).toEqual(['Loading…', 'box'])
  })
})

describe('its buttons', () => {
  it.each([
    ['schedule-run-now', {}, 'run', { now: 'script' as const }, 'schedule-now', 'Running its script'],
    ['schedule-pause', {}, 'pause', { paused: { why: null } }, 'schedule-pause', 'Resume'],
    ['schedule-pause', { paused: { why: null } }, 'resume', { paused: null }, 'schedule-pause', 'Pause'],
  ])('%s of %o asks at once, and shows the answer', async (button, before, path, after, part, words) => {
    await opened(before)
    const ask = `POST /api/schedules/A/${path}`
    answer(ask, { status: 200, body: aSchedule('A', { ...before, ...after }) })
    await click(button)
    expect(sent()).toEqual([ask])
    expect(text(part)).toBe(words)
  })

  it('an answer does not undo a newer event', async () => {
    await opened()
    answer('POST /api/schedules/A/run', { later: event().then(() => ({ status: 200, body: aSchedule('A') })) })
    await click('schedule-run-now')
    await settle()
    expect(text('schedule-now')).toBe('Running its script')

    async function event() {
      await Promise.resolve()
      lastSocket().serverSend({
        machine: 'local',
        seq: 2,
        type: 'schedule.changed',
        session: null,
        data: aSchedule('A', { now: 'script' }),
      })
    }
  })

  it('one that is gone leaves the sidebar', async () => {
    await opened()
    answer('POST /api/schedules/A/run', error(404, 'SCHEDULE_NOT_FOUND', 'Schedule not found.'))
    await click('schedule-run-now')
    expect(find('schedule-dialog').exists()).toBe(false)
    expect(find('schedules-toggle').exists()).toBe(false)
  })

  it('a failure is told next to them', async () => {
    await opened()
    answer('POST /api/schedules/A/pause', error(500, 'INTERNAL', 'The database is busy.'))
    await click('schedule-pause')
    const told = find('schedule-error')
    expect(told.text()).toBe('The database is busy.')
    expect(told.element.closest('footer')!.contains(find('schedule-pause').element)).toBe(true)
  })

  it('Delete asks first', async () => {
    await opened()
    answer('DELETE /api/schedules/A', { status: 204 })
    await click('schedule-delete')
    expect(text('schedule-confirm')).toBe(
      "Delete this schedule?It won't run again. Conversations it opened stay.",
    )
    expect(wrapper.findAll('dialog')).toHaveLength(1)
    expect(document.activeElement).toBe(find('schedule-keep').element)
    await click('schedule-keep')
    expect(sent()).toEqual([])
    expect(document.activeElement).toBe(find('schedule-delete').element)

    await click('schedule-delete')
    await click('schedule-confirm-delete')
    expect(sent()).toEqual(['DELETE /api/schedules/A'])
    expect(find('schedule-dialog').exists()).toBe(false)
    expect(find('schedules-toggle').exists()).toBe(false)
  })

  it('Escape leaves the question, then the schedule', async () => {
    await opened()
    await click('schedule-delete')
    const dialog = wrapper.get('dialog')
    await dialog.trigger('cancel')
    await settle()
    expect(find('schedule-confirm').exists()).toBe(false)
    await dialog.trigger('cancel')
    await settle()
    expect(find('schedule-dialog').exists()).toBe(false)
  })
})

describe('closing it', () => {
  it('gives the focus back to its row', async () => {
    await show([aSchedule('A')])
    await click('schedules-toggle')
    const row = find('schedule').element as HTMLElement
    row.focus()
    await click('schedule')
    await send('schedule.changed', 2, aSchedule('A', { name: 'New name' }))
    await wrapper.get('[data-test=schedule-dialog] [aria-label=Close]').trigger('click')
    await settle()
    expect(document.activeElement).toBe(row)
    expect(row.textContent).toContain('New name')
  })

  it('happens when another deletes it', async () => {
    await opened()
    await send('schedule.removed', 2, { id: 'A' })
    expect(ui.dialog).toBe('none')
    expect(find('schedule-dialog').exists()).toBe(false)
  })
})
