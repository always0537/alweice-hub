import { beforeEach, describe, expect, it } from 'vitest'
import type { Mail } from '../src/api'
import { sessionsState } from '../src/sessions'
import { answer, lastSocket, open, sessionOf, settle, state, useFakeCore, wrapper } from './harness'

useFakeCore()

beforeEach(() => {
  sessionsState.sessions = null
  sessionsState.hasAgents = null
})

const TEXT = '**done?** <b>x</b>\n\n- one'

const mailOf = (text = TEXT, title = 'Fix sign-in'): Mail => ({
  from: { session: 'S2', title, agent: 'Codex', machine: 'OFFICE-PC' },
  text,
})
const user = (text: string, over: object = {}) => ({ type: 'user', text, ...over })

async function openS1(over: object = {}) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [] } })
  answer('GET /api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S1', { state: 'running' })], seq: 0, run: 'R' },
  })
  answer('GET /api/sessions/S1/items', {
    status: 200,
    body: {
      items: [],
      unavailable: false,
      session: sessionOf('S1', { state: 'running' }),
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

function theMail(source = 'From Fix sign-in (Codex, OFFICE-PC)') {
  expect(all('mail')).toHaveLength(1)
  const mail = all('mail')[0]
  expect(mail.get('[data-test=mail-from]').text()).toBe(source)
  expect(mail.get('[data-test=item-text]').element.textContent).toBe(TEXT)
  return mail
}

async function openFind() {
  const init = { key: 'f', ctrlKey: true, bubbles: true, cancelable: true }
  window.dispatchEvent(new KeyboardEvent('keydown', init))
  await settle()
}

async function count(query: string) {
  await wrapper.get('[data-test=find-input]').setValue(query)
  await settle()
  return wrapper.get('[data-test=find-count]').text()
}

describe('a message of another session', () => {
  it('shows its source and text while it is queued, and once it was read', async () => {
    await openS1()
    await send(6, 'prompt_queued', { queueId: 'p1', text: TEXT, mail: mailOf() })
    expect(theMail().find('[data-test=queued]').exists()).toBe(true)

    await send(7, 'user_message', { queueId: 'p1', text: TEXT, mail: mailOf() })
    expect(theMail().find('[data-test=queued]').exists()).toBe(false)
    expect(all('not-sent')).toHaveLength(0)
  })

  it('shows them when the agent read it while it worked', async () => {
    await openS1()
    await send(6, 'user_message', { queueId: 'p1', text: TEXT, midTurn: true, mail: mailOf() })
    theMail()
  })

  it('is marked when it was not sent', async () => {
    await openS1()
    await send(6, 'prompt_queued', { queueId: 'p1', text: TEXT, mail: mailOf() })
    await send(7, 'prompt_dropped', { queueId: 'p1' })
    expect(theMail().get('[data-test=not-sent]').text()).toBe('Not sent')
  })

  it('shows them when the conversation is read again', async () => {
    await openS1({ items: [user('typed'), user(TEXT, { mail: mailOf() })] })
    theMail()
    expect(all('item-text')[0].text()).toBe('typed')
  })

  it('and when it is still queued then', async () => {
    await openS1({ queued: [{ queueId: 'p1', text: TEXT, mail: mailOf() }] })
    expect(theMail().find('[data-test=queued]').exists()).toBe(true)
  })

  it('is on the other side than what the user typed', async () => {
    await openS1({ items: [user('typed'), user(TEXT, { mail: mailOf() })] })
    const box = (n: number) => all('item-text')[n].element.parentElement!.classList
    expect(box(0).contains('self-end')).toBe(true)
    expect(box(1).contains('self-start')).toBe(true)
    expect(box(1).contains('self-end')).toBe(false)
  })

  it('shows Markdown and HTML as they were written', async () => {
    const title = '<i>a</i> **b**'
    await openS1({ items: [user(TEXT, { mail: mailOf(TEXT, title) })] })
    const mail = theMail(`From ${title} (Codex, OFFICE-PC)`)
    expect(mail.findAll('b, i, strong, li, ul')).toHaveLength(0)
  })

  it.each(['', '  '])('of a session without a title (%j) names it as the list does', async (title) => {
    await openS1({ items: [user(TEXT, { mail: mailOf(TEXT, title) })] })
    theMail('From New conversation (Codex, OFFICE-PC)')
  })

  it('is found by its text, not by its source', async () => {
    await openS1({ items: [user(TEXT, { mail: mailOf() })] })
    await openFind()
    expect(await count('<b>x</b>')).toBe('1/1')
    expect(await count('OFFICE-PC')).toBe('No results')
  })
})

describe('a message of the Hub', () => {
  const hubMail = (news: object, machine = 'dev-box'): Mail => ({
    kind: 'hub',
    from: { session: '', title: 'Alweice Hub', agent: '', machine },
    hub: { event: '', schedules: true, unanswered: false, ...news },
    text: '',
  })
  const UPDATED = { event: 'updated', version: '0.22.0' }
  const SAYS: [object, string][] = [
    [{ event: 'stop' }, 'Asked to stop at a safe point: Alweice Hub is about to restart.'],
    [UPDATED, 'Alweice Hub was updated to 0.22.0. Asked to go on.'],
    [{ event: 'restarted' }, 'Alweice Hub restarted. Asked to go on.'],
    [{ event: 'not_updated' }, 'Alweice Hub was not updated. Asked to go on.'],
    [{ ...UPDATED, idle: true }, 'Alweice Hub was updated to 0.22.0. Asked to check its schedules.'],
    [{ event: 'restarted', idle: true }, 'Alweice Hub restarted. Asked to check its schedules.'],
    [{ event: 'not_updated', idle: true }, 'Alweice Hub was not updated. Asked to check its schedules.'],
    [{ event: 'of a newer Hub' }, 'A message from Alweice Hub.'],
  ]

  function theHubMail(words: string, source = 'From Alweice Hub (dev-box)') {
    expect(all('mail')).toHaveLength(1)
    const mail = all('mail')[0]
    expect(mail.get('[data-test=mail-from]').text()).toBe(source)
    expect(mail.get('[data-test=item-text]').element.textContent).toBe(words)
    expect(mail.classes()).toContain('self-start')
    expect(mail.classes()).not.toContain('self-end')
    return mail
  }

  it.each(SAYS)('%j: says so while it is queued, once read, and read again', async (news, words) => {
    const mail = hubMail(news)
    await openS1()
    await send(6, 'prompt_queued', { queueId: 'p1', text: '', mail })
    expect(theHubMail(words).find('[data-test=queued]').exists()).toBe(true)
    await send(7, 'user_message', { queueId: 'p1', text: '', mail })
    expect(theHubMail(words).find('[data-test=queued]').exists()).toBe(false)

    wrapper.unmount()
    await openS1({ items: [user('', { mail })] })
    theHubMail(words)
  })

  it('names no machine when it does not know it', async () => {
    await openS1({ items: [user('', { mail: hubMail(UPDATED, '') })] })
    theHubMail('Alweice Hub was updated to 0.22.0. Asked to go on.', 'From Alweice Hub')
  })

  it('shows a version and a machine as they were written', async () => {
    const mail = hubMail({ event: 'updated', version: '<b>1</b>' }, '<i>box</i>')
    await openS1({ items: [user('', { mail })] })
    const source = 'From Alweice Hub (<i>box</i>)'
    const shown = theHubMail('Alweice Hub was updated to <b>1</b>. Asked to go on.', source)
    expect(shown.findAll('b, i')).toHaveLength(0)
  })

  it('is found by the words shown', async () => {
    await openS1({ items: [user('', { mail: hubMail(UPDATED) })] })
    await openFind()
    expect(await count('updated to')).toBe('1/1')
  })

  it.each(['report', 'newer'])('of another kind (%s): as a message of a session', async (kind) => {
    await openS1({ items: [user(TEXT, { mail: { ...mailOf(), kind } })] })
    theMail()
  })
})

describe('a message of a schedule', () => {
  const mail: Mail = {
    kind: 'schedule',
    from: { session: '', title: 'Daily work', agent: '', machine: '' },
    text: TEXT,
  }

  it('names the schedule while it is queued, and once it was read', async () => {
    await openS1()
    await send(6, 'prompt_queued', { queueId: 'p1', text: TEXT, mail })
    expect(theMail('From schedule Daily work').find('[data-test=queued]').exists()).toBe(true)

    await send(7, 'user_message', { queueId: 'p1', text: TEXT, mail })
    const read = theMail('From schedule Daily work')
    expect(read.find('[data-test=queued]').exists()).toBe(false)
    expect(read.findAll('b, strong, li')).toHaveLength(0)
  })
})
