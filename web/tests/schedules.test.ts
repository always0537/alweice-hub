import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { lockNow, lockState } from '../src/lock'
import { resetSchedules, schedulesState } from '../src/schedules'
import { momentText, whenText } from '../src/scheduleTimes'
import {
  answer,
  aSchedule,
  calls,
  error,
  lastSocket,
  later,
  open,
  settle,
  signOut,
  state,
  useFakeCore,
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
