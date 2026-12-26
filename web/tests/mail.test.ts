// A message another session sent (PRD-57): in the conversation, queued, not sent and read again it
// shows where it came from and its text as it was written, never as Markdown or HTML.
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

/** The one mail on screen: checks its source and text, and gives its entry. */
function theMail(source = 'From Fix sign-in (Codex, OFFICE-PC)') {
  expect(all('mail')).toHaveLength(1)
  const mail = all('mail')[0]
  expect(mail.get('[data-test=mail-from]').text()).toBe(source)
  expect(mail.get('[data-test=item-text]').element.textContent).toBe(TEXT)
  return mail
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
    const init = { key: 'f', ctrlKey: true, bubbles: true, cancelable: true }
    window.dispatchEvent(new KeyboardEvent('keydown', init))
    await settle()
    const count = async (query: string) => {
      await wrapper.get('[data-test=find-input]').setValue(query)
      await settle()
      return wrapper.get('[data-test=find-count]').text()
    }
    expect(await count('<b>x</b>')).toBe('1/1')
    expect(await count('OFFICE-PC')).toBe('No results')
  })
})
