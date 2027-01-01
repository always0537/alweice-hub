import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView, Schedule, ScheduleRun, Session } from '../src/api'
import { lockNow, lockState } from '../src/lock'
import { resetSchedules, schedulesState } from '../src/schedules'
import { momentText, whenText } from '../src/scheduleTimes'
import { closeDialog, ui } from '../src/ui'
import { tabs } from '../src/workspace/tabs'
import {
  answer,
  aSchedule,
  calls,
  error,
  lastSocket,
  later,
  open,
  sessionOf,
  settle,
  signOut,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

beforeEach(() => {
  answer('GET /api/auth/state', state(true, true))
})

afterEach(() => {
  lockState.locked = false
  resetSchedules()
})

const listOf = (seq: number, ...schedules: ReturnType<typeof aSchedule>[]) => ({
  status: 200,
  body: { schedules, seq },
})
const reads = () => calls.filter((c) => c.method === 'GET' && c.path === '/api/schedules').length
const names = () => schedulesState.list?.map((s) => s.name) ?? null

async function send(type: string, seq: number, data: object, machine = 'local') {
  lastSocket().serverSend({ machine, seq, type, session: null, data })
  await settle()
}

async function openWith(...lists: Parameters<typeof answer>[1][]) {
  answer('GET /api/schedules', ...lists)
  await open('/')
  lastSocket().serverOpen()
  await send('hello', 0, { run: 'R' })
}

const aRun = (state: ScheduleRun['state']): ScheduleRun => ({
  at: 100,
  late: false,
  state,
  why: null,
  session: null,
})

describe('following the schedules of the Hub', () => {
  it('reads them once signed in, and follows the events', async () => {
    await openWith(listOf(5, aSchedule('A', { name: 'Daily work' })))
    expect(names()).toEqual(['Daily work'])

    await send('schedule.changed', 6, aSchedule('B', { name: 'Evening' }))
    expect(names()).toEqual(['Daily work', 'Evening'])
    await send('schedule.changed', 7, aSchedule('A', { name: 'Morning' }))
    expect(names()).toEqual(['Morning', 'Evening'])
    await send('schedule.removed', 8, { id: 'A' })
    expect(names()).toEqual(['Evening'])
    expect(reads()).toBe(1)
  })

  it('leaves the events of other Hubs alone', async () => {
    await openWith(listOf(5, aSchedule('A', { name: 'Daily work' })))
    await send('schedule.changed', 90, aSchedule('B'), 'm1')
    await send('schedule.removed', 91, { id: 'A' }, 'm1')
    expect(names()).toEqual(['Daily work'])
  })

  it('reads them again when events were missed', async () => {
    await openWith(listOf(5, aSchedule('A')), listOf(20, aSchedule('B')))
    expect(reads()).toBe(1)
    await send('resync', 20, {})
    expect(names()).toEqual(['Schedule B'])
    expect(reads()).toBe(2)
  })

  it('reads them again when the events start later than what it read', async () => {
    answer('GET /api/sessions', { status: 200, body: { sessions: [], seq: 9, run: 'R' } })
    answer('GET /api/quotas', { status: 200, body: { seq: 9, quotas: [] } })
    await openWith(listOf(5, aSchedule('A')), listOf(9, aSchedule('B')))
    expect(names()).toEqual(['Schedule B'])
    expect(reads()).toBe(2)
  })

  it('keeps what an event said while it was reading', async () => {
    const slow = later()
    await openWith(listOf(5, aSchedule('A'), aSchedule('B')), slow.reply)
    await send('resync', 10, {})
    await send('schedule.changed', 11, aSchedule('A', { name: 'Old words' }))
    await send('schedule.changed', 13, aSchedule('A', { name: 'New words' }))
    await send('schedule.removed', 14, { id: 'B' })
    slow.give(listOf(12, aSchedule('A', { name: 'Words between' }), aSchedule('B')))
    await settle()
    expect(names()).toEqual(['New words'])
  })

  it('does not take an event older than the list', async () => {
    await openWith(listOf(12, aSchedule('A', { name: 'Newest' })))
    await send('schedule.changed', 11, aSchedule('A', { name: 'Older' }))
    expect(names()).toEqual(['Newest'])
  })

  it('reads them with the next event after it could not', async () => {
    await openWith(error(500, 'INTERNAL', 'Broken.'), listOf(7, aSchedule('A')))
    expect(names()).toBeNull()
    await send('schedule.changed', 6, aSchedule('A'))
    expect(names()).toEqual(['Schedule A'])
  })

  it('forgets them when locked or signed out', async () => {
    await openWith(listOf(5, aSchedule('A')))
    lockNow()
    await settle()
    expect(names()).toBeNull()
    lockState.locked = false
    await settle()
    expect(names()).toEqual(['Schedule A'])

    answer('POST /api/auth/logout', { status: 204 })
    await signOut()
    expect(names()).toBeNull()
  })
})

describe('when a schedule comes', () => {
  it.each([
    ['0 7 * * *', 'Every day 07:00'],
    ['30 8 * * 1-5', 'Weekdays 08:30'],
    ['0 8 * * 1', 'Every Monday 08:00'],
    ['0 8 * * 4,1', 'Every Mon, Thu 08:00'],
    ['0 8 * * 7', 'Every Sunday 08:00'],
    ['0 7 1 * *', 'Day 1 of every month 07:00'],
    ['*/30 * * * *', 'Every 30 minutes'],
    ['*/1 * * * *', 'Every minute'],
    ['* * * * *', 'Every minute'],
    ['15 * * * *', 'Every hour at :15'],
    ['5 * * * *', 'Every hour at :05'],
    ['0 * * * *', 'Every hour'],
  ])('%s is %s', (cron, words) => {
    expect(whenText({ cron, at: null })).toBe(words)
  })

  it.each([
    '*/7 * * * *',
    '0 */2 * * *',
    '0 7 * 1 *',
    '0 7 1 * 1',
    '0 7 1,15 * *',
    '0 9-17 * * *',
    '0 7 * * MON',
    '0 7 * * 1-3',
    '*/30 7 * * *',
  ])('%s stays as it is', (cron) => {
    expect(whenText({ cron, at: null })).toBe(cron)
  })

  it('a single time', () => {
    expect(whenText({ cron: null, at: '2027-01-02T18:00' })).toBe('Once, Jan 2 18:00')
  })
})

describe('a moment', () => {
  const NOW = new Date(2027, 0, 5, 17, 30)
  const textAt = (...at: [number, number, number, number, number]) =>
    momentText(new Date(...at).getTime() / 1000, NOW.getTime())

  it('is a time today, a weekday within six days, else a date', () => {
    expect(textAt(2027, 0, 5, 18, 0)).toBe('18:00')
    expect(textAt(2027, 0, 6, 0, 5)).toBe('Wed 00:05')
    expect(textAt(2027, 0, 11, 8, 0)).toBe('Mon 08:00')
    expect(textAt(2027, 0, 12, 8, 0)).toBe('Jan 12 08:00')
  })

  it('has a date when it was before today', () => {
    expect(textAt(2027, 0, 5, 7, 0)).toBe('07:00')
    expect(textAt(2027, 0, 4, 7, 0)).toBe('Jan 4 07:00')
  })
})

describe('schedules in the sidebar', () => {
  const NOW = new Date(2027, 0, 5, 12, 0)
  const secondsAt = (day: number, hour: number) => new Date(2027, 0, day, hour).getTime() / 1000
  const TODAY = secondsAt(5, 18)
  const MONDAY = secondsAt(11, 8)
  const VIEW = 'alweice-hub-sidebar-view'

  beforeEach(() => vi.useFakeTimers({ toFake: ['Date'], now: NOW }))
  afterEach(() => {
    vi.useRealTimers()
    closeDialog()
  })

  const listed = (sessions: Session[], over: object = {}) => ({
    status: 200,
    body: { sessions, seq: 1, run: 'R', ...over },
  })
  async function show(schedules: Schedule[], sessions: Session[] = []) {
    answer('GET /api/sessions', listed(sessions))
    await openWith(listOf(1, ...schedules))
  }
  const find = (name: string) => wrapper.find(`[data-test=${name}]`)
  const textsOf = (name: string) => wrapper.findAll(`[data-test=${name}]`).map((n) => n.text())
  const unfold = () => wrapper.get('[data-test=schedules-toggle]').trigger('click')
  const S1 = (over: Partial<Session> = {}) => sessionOf('S1', { state: 'running', ...over })
  const ofS1 = (id: string, over: Partial<Schedule> = {}) => aSchedule(id, { session: 'S1', ...over })

  it.each<[string, Schedule[], string]>([
    ['the next time', [ofS1('A', { nextAt: TODAY })], '18:00'],
    ['that it is paused', [ofS1('A', { nextAt: null, paused: { why: null } })], 'Paused'],
    [
      'the first of two',
      [ofS1('A', { nextAt: MONDAY }), ofS1('B', { nextAt: TODAY })],
      '18:00 +1',
    ],
  ])('the card of a conversation has a clock with %s', async (_, schedules, words) => {
    const background = [{ id: 'b', kind: 'shell' as const, description: '', startedAt: null }]
    await show(schedules, [S1({ background })])
    expect(textsOf('session-clock')).toEqual([words])
    expect(textsOf('background-count')).toEqual(['1'])
    expect(find('schedules-toggle').exists()).toBe(false)
  })

  it('a conversation without a schedule has no clock', async () => {
    await show([aSchedule('A', { session: 'S1', machine: 'm1' })], [S1()])
    expect(find('session').exists()).toBe(true)
    expect(find('session-clock').exists()).toBe(false)
  })

  it('the clock opens the first schedule, not the conversation', async () => {
    await show([ofS1('A', { nextAt: MONDAY }), ofS1('B', { nextAt: TODAY })], [S1()])
    const clock = find('session-clock')
    expect(clock.element.closest('a')).toBeNull()
    await clock.trigger('click')
    expect([ui.dialog, ui.schedule]).toEqual(['schedule', 'B'])
    expect(tabs.value).toEqual([])
  })

  it('a conversation says which schedule opened it, also once that is renamed or gone', async () => {
    const schedule = { id: 'A', name: 'Daily work', run: 'R1' }
    await show([aSchedule('A', { name: 'Daily work' })], [S1({ schedule })])
    const told = () => find('session-opened-by').attributes('data-tip')
    expect(told()).toBe('Opened by schedule Daily work')
    const title = find('session-title').element
    const mark = find('session-opened-by').element
    expect(mark.compareDocumentPosition(title)).toBe(Node.DOCUMENT_POSITION_FOLLOWING)

    await send('schedule.changed', 2, aSchedule('A', { name: 'Morning' }))
    expect(told()).toBe('Opened by schedule Daily work')
    await send('schedule.removed', 3, { id: 'A' })
    expect(told()).toBe('Opened by schedule Daily work')
  })

  it('a folder has them in its first row, folded until it is opened', async () => {
    await show([aSchedule('A', { name: 'One' }), aSchedule('B', { name: 'Two' })], [S1()])
    expect(textsOf('schedules-toggle')).toEqual(['Schedules (2)'])
    expect(find('card-list').element.firstElementChild!.contains(find('schedules-toggle').element)).toBe(true)
    expect(find('schedule').exists()).toBe(false)
    await unfold()
    expect(textsOf('schedule-name')).toEqual(['One', 'Two'])
    expect(JSON.parse(localStorage.getItem(VIEW)!)).toMatchObject({ expanded: ['sc:/w'] })

    await find('project-toggle').trigger('click')
    expect(textsOf('group-count')).toEqual(['1'])
  })

  it('a folder without conversations is not told to have none', async () => {
    await show([aSchedule('A', { cwd: 'F:\\work\\assistant' })])
    expect(textsOf('project-name')).toEqual(['assistant'])
    expect(textsOf('schedules-toggle')).toEqual(['Schedules (1)'])
    expect(find('sidebar-no-sessions').exists()).toBe(false)
  })

  it.each<[string, Partial<Schedule>, string[]]>([
    ['not run yet', { nextAt: TODAY }, ['18:00', 'Not yet']],
    [
      'that failed',
      { nextAt: MONDAY, lastRun: aRun('failed') },
      ['Mon 08:00', 'Failed'],
    ],
    ['in its script', { now: 'script', lastRun: aRun('started') }, ['Running its script', 'Started']],
    ['with nothing to do', { nextAt: TODAY, lastRun: aRun('nothing') }, ['18:00', 'Nothing to do']],
    ['that is paused', { paused: { why: 'Gone' }, lastRun: aRun('done') }, ['Paused', 'Done']],
    [
      'whose script found nothing since',
      { nextAt: TODAY, lastRun: aRun('done'), lastCheck: { at: 200, state: 'nothing', why: null } },
      ['18:00', 'Nothing to do'],
    ],
    [
      'whose script found work',
      { nextAt: TODAY, lastRun: aRun('done'), lastCheck: { at: 200, state: 'work', why: null } },
      ['18:00', 'Done'],
    ],
  ])('a row of one %s', async (_, over, words) => {
    await show([aSchedule('A', over)])
    await unfold()
    expect([...textsOf('schedule-next'), ...textsOf('schedule-last')]).toEqual(words)
  })

  it('one whose conversation is gone is at the bottom, and opens', async () => {
    await show([aSchedule('A', { session: 'gone' })], [S1()])
    const group = wrapper.get('[data-test=schedule-group]')
    await group.get('[data-test=schedules-toggle]').trigger('click')
    await group.get('[data-test=schedule]').trigger('click')
    expect([ui.dialog, ui.schedule]).toEqual(['schedule', 'A'])
  })

  it('those of an offline machine are under it, and dimmed', async () => {
    const machine: MachineView = {
      id: 'm1',
      name: 'box',
      target: 'wc@box',
      os: 'linux',
      state: 'offline',
      reason: null,
      actions: [],
      warnings: [],
      compatible: true,
      remoteVersion: '0.8.0',
      remoteApi: 1,
    }
    answer('GET /api/machines', { status: 200, body: { machines: [machine], configHosts: [] } })
    answer('GET /api/machines/m1/api/sessions', listed([S1()], { offline: true }))
    answer('GET /api/machines/m1/api/agents', error(503, 'MACHINE_OFFLINE', 'offline'))
    await show([aSchedule('A', { machine: 'm1' }), aSchedule('B')])
    const there = wrapper.get('[data-machine=m1]')
    await there.get('[data-test=schedules-toggle]').trigger('click')
    const row = there.get('[data-test=schedule]')
    expect(row.text()).toContain('Schedule A')
    expect(row.element.closest('li')!.dataset.offline).toBe('true')
    expect(there.get('[data-test=session]').element.closest('li')!.dataset.offline).toBe('true')
  })
})
