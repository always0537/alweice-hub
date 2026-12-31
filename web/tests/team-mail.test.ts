import { beforeEach, describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import type { Mail, Report, Request } from '../src/api'
import MailSource from '../src/components/conversation/MailSource.vue'
import { sessionsState } from '../src/sessions'
import { answer, lastSocket, open, sessionOf, settle, state, useFakeCore, wrapper } from './harness'

useFakeCore()

beforeEach(() => {
  sessionsState.sessions = null
  sessionsState.hasAgents = null
})

const TEXT = '**done?** <b>x</b>\n\n- one'
const from = { session: 'S2', title: 'Fix tests', agent: 'agy', machine: 'dev-box' }
const lead = { session: 'S3', title: 'Ship v1', agent: 'Work', machine: 'OFFICE-PC' }

const mailOf = (over: Partial<Mail> = {}): Mail => ({ from, text: TEXT, ...over })
const reportOf = (report: Report, text = TEXT) => mailOf({ kind: 'report', report, text })
const task = mailOf({ kind: 'task', lead })
const done = reportOf({ state: 'done' }, 'All tests pass now')
const request: Request = {
  requestId: 'g1-q2',
  kind: 'permission',
  title: 'git push',
  body: null,
  options: [],
}

async function openS1(over: object = {}) {
  const session = sessionOf('S1', { state: 'running' })
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions: [session], seq: 0, run: 'R' } })
  answer('GET /api/sessions/S1/items', {
    status: 200,
    body: {
      items: [],
      unavailable: false,
      session,
      pending: [],
      queued: [],
      turnRunning: false,
      seq: 5,
      model: null,
      mode: null,
      models: [],
      modes: [],
      ...over,
    },
  })
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
}

async function send(seq: number, type: string, data: object) {
  lastSocket().serverSend({ machine: 'local', seq, type: `session.${type}`, session: 'S1', data })
  await settle()
}

const all = (name: string) => wrapper.findAll(`[data-test=${name}]`)

function theMail() {
  expect(all('mail')).toHaveLength(1)
  return all('mail')[0]!
}

describe('mail in a team', () => {
  it.each([
    ['a task', task, 'Task from Fix tests (agy, dev-box)'],
    ['a message of the lead', mailOf({ kind: 'lead' }), 'From your lead, Fix tests (agy, dev-box)'],
    ['any other', mailOf(), 'From Fix tests (agy, dev-box)'],
  ])('%s says where it is from, with its text as it was written', async (_, mail, source) => {
    await openS1({ items: [{ type: 'user', text: TEXT, mail }] })
    expect(theMail().get('[data-test=mail-from]').text()).toBe(source)
    expect(theMail().get('[data-test=item-text]').element.textContent).toBe(TEXT)
    expect(theMail().findAll('b, strong, li')).toHaveLength(0)
    expect(theMail().classes()).toContain('self-start')
  })

  it.each<[Report, string]>([
    [{ state: 'done' }, 'Done'],
    [{ state: 'done', background: 1 }, 'Done · 1 background task running'],
    [{ state: 'failed' }, 'Failed'],
    [{ state: 'failed', reason: 'out of memory' }, 'Failed: out of memory'],
    [
      { state: 'failed', reason: 'quota', background: 2 },
      'Failed · usage limit · 2 background tasks running',
    ],
    [{ state: 'stopped' }, 'Stopped'],
    [{ state: 'ended' }, 'Ended'],
    [{ state: 'asks', request }, 'Asks: git push'],
    [{ state: 'reminder', request }, 'Still waiting: git push'],
    [{ state: 'joined' }, 'Joined your team'],
    [{ state: 'left', how: 'moved' }, 'Left your team'],
    [{ state: 'left', how: 'removed' }, 'Removed from the Hub'],
    [
      { state: 'answered', requestId: 'g1-q2', label: 'Allow once', by: 'user' },
      'Answered by you: Allow once',
    ],
    [{ state: 'answered', requestId: 'g1-q2' }, 'Cancelled'],
  ])('a report %j says how the worker is', (report, status) => {
    const source = mount(MailSource, { props: { mail: reportOf(report) } })
    expect(source.get('[data-test=mail-from]').text()).toBe(`Fix tests (agy, dev-box) · ${status}`)
    source.unmount()
  })

  it('a report shows what the user told the worker, and its last reply', async () => {
    const mail = reportOf({ state: 'done', userSaid: ['Skip the slow ones', '<b>Now</b>'] })
    await openS1({ items: [{ type: 'user', text: TEXT, mail }] })
    expect(all('mail-said').map((said) => said.text())).toEqual([
      'You told it: Skip the slow ones',
      'You told it: <b>Now</b>',
    ])
    expect(theMail().get('[data-test=item-text]').element.textContent).toBe(TEXT)
  })

  it('a report without a reply has no empty box', async () => {
    const mail = reportOf({ state: 'joined' }, '')
    await openS1({ items: [{ type: 'user', text: '', mail }] })
    expect(theMail().find('[data-test=item-text]').exists()).toBe(false)
  })

  it.each([
    ['kind', { ...mailOf(), kind: 'news' }],
    ['state', { ...mailOf(), kind: 'report', report: { state: 'asleep', userSaid: ['x'] } }],
    ['request', { ...mailOf(), kind: 'report', report: { state: 'asks' } }],
    ['report', { ...mailOf(), kind: 'report' }],
  ])('with a %s it does not know is shown as any mail', async (_, mail) => {
    await openS1({ items: [{ type: 'user', text: TEXT, mail }] })
    expect(theMail().get('[data-test=mail-from]').text()).toBe('From Fix tests (agy, dev-box)')
    expect(theMail().get('[data-test=item-text]').element.textContent).toBe(TEXT)
    expect(all('mail-said')).toHaveLength(0)
  })
})

describe('reports that come with the next message', () => {
  const notes = [done, reportOf({ state: 'ended' }, 'Bye')]
  const prompt = { text: 'How is it going?', notes }

  function theNotes() {
    const item = wrapper.get('[data-test=item]')
    const shown = item.findAll('[data-test=note]')
    expect(shown.map((note) => note.get('[data-test=mail-from]').text())).toEqual([
      'Fix tests (agy, dev-box) · Done',
      'Fix tests (agy, dev-box) · Ended',
    ])
    expect(shown.map((note) => note.get('[data-test=note-text]').text())).toEqual([
      'All tests pass now',
      'Bye',
    ])
    for (const note of shown) expect(note.classes()).toContain('self-start')
    const typed = item.get('[data-test=item-text]')
    expect(typed.text()).toBe('How is it going?')
    expect(typed.element.closest('.self-end')).not.toBeNull()
    const after = shown[1]!.element.compareDocumentPosition(typed.element)
    expect(after & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    return item
  }

  it('are blocks of their own before it, while it is queued and once it was read', async () => {
    await openS1()
    await send(6, 'prompt_queued', { queueId: 'p1', ...prompt })
    expect(theNotes().find('[data-test=queued]').exists()).toBe(true)
    await send(7, 'user_message', { queueId: 'p1', ...prompt })
    expect(theNotes().find('[data-test=queued]').exists()).toBe(false)
  })

  it('stay with a message that was not sent', async () => {
    await openS1()
    await send(6, 'prompt_queued', { queueId: 'p1', ...prompt })
    await send(7, 'prompt_dropped', { queueId: 'p1' })
    expect(theNotes().find('[data-test=not-sent]').exists()).toBe(true)
  })

  it('look the same when the conversation is read again', async () => {
    await openS1({ items: [{ type: 'user', ...prompt }] })
    theNotes()
  })

  it('and when the message is still queued then', async () => {
    await openS1({ queued: [{ queueId: 'p1', ...prompt }] })
    expect(theNotes().find('[data-test=queued]').exists()).toBe(true)
  })
})

describe('the kind of a mail', () => {
  it('stays the same while it is queued, once it was read and when it was not sent', async () => {
    await openS1()
    const source = () => theMail().get('[data-test=mail-from]').text()
    await send(6, 'prompt_queued', { queueId: 'p1', text: TEXT, mail: task })
    expect(source()).toBe('Task from Fix tests (agy, dev-box)')
    await send(7, 'prompt_dropped', { queueId: 'p1' })
    expect(source()).toBe('Task from Fix tests (agy, dev-box)')
    expect(theMail().find('[data-test=not-sent]').exists()).toBe(true)
  })
})
