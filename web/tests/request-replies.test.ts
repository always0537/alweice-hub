// Typing in the card of a request (PRD-70): an answer of one's own to a question, and a message
// instead of an answer.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { computed } from 'vue'
import type { Question, Request } from '../src/api'
import { machineKey } from '../src/components/conversation/machine'
import RequestCard from '../src/components/conversation/RequestCard.vue'
import { machinesState } from '../src/machines'
import { sessionsState } from '../src/sessions'
import {
  answer,
  calls,
  error,
  lastSocket,
  open,
  router,
  sessionOf,
  setTouchPrimary,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { machine } from './project-plugins-helpers'

useFakeCore()

const mounted: VueWrapper[] = []
afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
})

const permission: Request = {
  requestId: 'r1',
  kind: 'permission',
  title: 'Run ls',
  body: null,
  options: [
    { id: 'allow', label: 'Allow once' },
    { id: 'deny', label: 'Deny' },
  ],
}
const plan: Request = { ...permission, kind: 'plan', title: 'Plan', body: 'Step one' }
const colours: Question = {
  id: '0',
  text: 'Which colour?',
  multi: false,
  own: true,
  options: [
    { id: '0', label: 'Red' },
    { id: '1', label: 'Blue' },
  ],
}
const asking = (...questions: Question[]): Request => ({
  ...permission,
  kind: 'question',
  title: 'Questions',
  options: [],
  questions,
})

const PATH = '/api/sessions/S1/requests/r1'

function card(request: Request, viewOnly = false, on = 'local') {
  const w = mount(RequestCard, {
    props: { sessionId: 'S1', request, viewOnly },
    global: { provide: { [machineKey as symbol]: computed(() => on) } },
    attachTo: document.body,
  })
  mounted.push(w)
  return w
}
const at = (w: VueWrapper, name: string) => w.find(`[data-test=${name}]`)
const checked = (w: VueWrapper, name: string) =>
  w.findAll(`[data-test=${name}]`).map((o) => (o.element as HTMLInputElement).checked)
const bodies = (path = PATH) =>
  calls.filter((c) => c.method === 'POST' && c.path === path).map((c) => JSON.parse(c.body!))
const disabled = (w: VueWrapper, name: string) => at(w, name).attributes('disabled') !== undefined

describe('an answer of one’s own', () => {
  beforeEach(() => answer(`POST ${PATH}`, { status: 204 }))

  it('is picked by typing, and stays typed while another option is picked', async () => {
    const w = card(asking(colours))
    await w.findAll('[data-test=question-option]')[0]!.setValue(true)
    expect(checked(w, 'question-option')).toEqual([true, false])

    await at(w, 'question-own-text').setValue('Purple ')
    expect(checked(w, 'question-option')).toEqual([false, false])
    expect(checked(w, 'question-own')).toEqual([true])

    await w.findAll('[data-test=question-option]')[1]!.setValue(true)
    expect(checked(w, 'question-own')).toEqual([false])
    expect((at(w, 'question-own-text').element as HTMLInputElement).value).toBe('Purple ')
    await w.get('form').trigger('submit')
    await flushPromises()
    expect(bodies()).toEqual([{ answers: { '0': ['1'] } }])

    // A click in the line picks it again.
    await at(w, 'question-own-text').trigger('click')
    expect(checked(w, 'question-option')).toEqual([false, false])
    expect(checked(w, 'question-own')).toEqual([true])
    await w.get('form').trigger('submit')
    await flushPromises()
    expect(bodies()[1]).toEqual({ answers: { '0': [] }, own: { '0': 'Purple ' } })
  })

  it('cannot be sent while picked and empty', async () => {
    const w = card(asking({ ...colours, multi: true }))
    await w.findAll('[data-test=question-option]')[0]!.setValue(true)
    expect(disabled(w, 'submit-answer')).toBe(false)
    await at(w, 'question-own').setValue(true)
    expect(disabled(w, 'submit-answer')).toBe(true)
    await at(w, 'question-own-text').setValue('  ')
    expect(disabled(w, 'submit-answer')).toBe(true)
    await w.get('form').trigger('submit')
    await flushPromises()
    expect(bodies()).toEqual([])
    await at(w, 'question-own').setValue(false)
    expect(disabled(w, 'submit-answer')).toBe(false)
  })

  it('goes with the options picked where several may be', async () => {
    const w = card(asking({ ...colours, multi: true }, { ...colours, id: '1', own: undefined }))
    // Only the first question takes one.
    expect(w.findAll('[data-test=question-own-text]')).toHaveLength(1)
    await at(w, 'question-own-text').setValue('Purple')
    const options = w.findAll('[data-test=question-option]')
    await options[1]!.setValue(true)
    await options[2]!.setValue(true)
    expect(checked(w, 'question-own')).toEqual([true])
    await w.get('form').trigger('submit')
    await flushPromises()
    expect(bodies()).toEqual([{ answers: { '0': ['1'], '1': ['0'] }, own: { '0': 'Purple' } }])
  })

  it('is not sent by Enter in its line', async () => {
    const w = card(asking(colours))
    await at(w, 'question-own-text').setValue('Purple')
    const enter = new KeyboardEvent('keydown', { key: 'Enter', cancelable: true, bubbles: true })
    at(w, 'question-own-text').element.dispatchEvent(enter)
    // jsdom submits no form on a key: that the browser would is what this stops.
    expect(enter.defaultPrevented).toBe(true)
    await flushPromises()
    expect(bodies()).toEqual([])
  })
})

describe('a message instead of an answer', () => {
  beforeEach(() => answer(`POST ${PATH}`, { status: 204 }))

  it.each([
    ['a permission', permission],
    ['a plan', plan],
    ['a question not answered', asking(colours)],
  ])('answers %s', async (_, request) => {
    const w = card(request)
    expect(at(w, 'reply-hint').text()).toContain('means no for now')
    expect(disabled(w, 'send-reply')).toBe(true)
    await at(w, 'reply-text').setValue(' \n')
    expect(disabled(w, 'send-reply')).toBe(true)
    await at(w, 'reply-text').trigger('keydown', { key: 'Enter' })
    await at(w, 'reply-text').setValue('Why? ')
    await at(w, 'send-reply').trigger('click')
    await flushPromises()
    expect(bodies()).toEqual([{ reply: 'Why? ' }])
  })

  it('is sent by Enter on a computer, not while composing or with Shift', async () => {
    const w = card(permission)
    const field = at(w, 'reply-text')
    await field.setValue('Why?')
    await field.trigger('keydown', { key: 'Enter', isComposing: true })
    await field.trigger('keydown', { key: 'Enter', shiftKey: true })
    await flushPromises()
    expect(bodies()).toEqual([])
    await field.trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(bodies()).toEqual([{ reply: 'Why?' }])
  })

  it('is sent only by the button on a touch device', async () => {
    setTouchPrimary(true)
    const w = card(permission)
    await at(w, 'reply-text').setValue('Why?')
    await at(w, 'reply-text').trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(bodies()).toEqual([])
    await at(w, 'send-reply').trigger('click')
    await flushPromises()
    expect(bodies()).toEqual([{ reply: 'Why?' }])
  })

  it('has no field in a conversation that is only read', () => {
    const w = card(asking(colours), true)
    for (const name of ['reply-text', 'send-reply', 'question-own', 'question-own-text']) {
      expect(at(w, name).exists(), name).toBe(false)
    }
  })

  it('needs a machine whose Hub takes it', () => {
    machinesState.list = [
      machine('old', { features: ['files'] }),
      machine('new', { features: ['files', 'request-replies'] }),
    ]
    const old = card(asking(colours), false, 'old')
    expect(at(old, 'reply-text').exists()).toBe(false)
    expect(at(old, 'question-own-text').exists()).toBe(true)
    expect(at(card(permission, false, 'new'), 'reply-text').exists()).toBe(true)
  })
})

describe('what is typed in a card', () => {
  const viewOf = (id: string, pending: Request[]) => ({
    status: 200,
    body: {
      items: [],
      unavailable: false,
      session: sessionOf(id, { state: 'waiting' }),
      pending,
      queued: [],
      turnRunning: true,
      seq: 5,
      model: null,
      mode: null,
      models: [],
      modes: [],
    },
  })
  const ev = (seq: number, type: string, data: unknown) => ({
    machine: 'local',
    seq,
    type: `session.${type}`,
    session: 'S1',
    data,
  })
  async function send(event: unknown) {
    lastSocket().serverSend(event)
    await settle()
  }
  const typed = (name: string) => (at(wrapper, name).element as HTMLInputElement).value

  /** S1 and S2 both ask, their requests with the same id; S1 is shown. */
  async function openS1() {
    const waiting = (id: string) => sessionOf(id, { state: 'waiting' })
    sessionsState.sessions = null
    sessionsState.hasAgents = null
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/agents', { status: 200, body: { agents: [] } })
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [waiting('S1'), waiting('S2')], seq: 0, run: 'R' },
    })
    answer('GET /api/sessions/S1/items', viewOf('S1', [asking(colours)]))
    answer('GET /api/sessions/S2/items', viewOf('S2', [asking(colours)]))
    await open('/sessions/S1')
    lastSocket().serverOpen()
    await send({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  }

  it('stays when sending it fails, with the reason', async () => {
    answer(`POST ${PATH}`, error(424, 'AGENT_REJECTED', 'busy'))
    await openS1()
    await at(wrapper, 'reply-text').setValue('Why?')
    await at(wrapper, 'send-reply').trigger('click')
    await settle()
    expect(at(wrapper, 'request-error').text()).toBe('busy')
    expect(typed('reply-text')).toBe('Why?')
  })

  it('goes with the card when another window answers first', async () => {
    answer(`POST ${PATH}`, error(409, 'ALREADY_ANSWERED', 'Already answered.'))
    await openS1()
    await at(wrapper, 'reply-text').setValue('Why?')
    await at(wrapper, 'send-reply').trigger('click')
    await settle()
    expect(at(wrapper, 'request-error').exists()).toBe(false)
    await send(ev(6, 'request_closed', { requestId: 'r1', outcome: 'answered', label: 'Red' }))
    expect(at(wrapper, 'request').exists()).toBe(false)
    // The same id again is a new request.
    await send(ev(7, 'request', asking(colours)))
    expect(typed('reply-text')).toBe('')
  })

  it('is kept while another conversation is shown', async () => {
    await openS1()
    await at(wrapper, 'reply-text').setValue('Why?')
    await at(wrapper, 'question-own-text').setValue('Purple')

    await router.push('/sessions/S2')
    await settle()
    expect(at(wrapper, 'request').exists()).toBe(true)
    expect(typed('reply-text')).toBe('')
    expect(typed('question-own-text')).toBe('')

    await router.push('/sessions/S1')
    await settle()
    expect(typed('reply-text')).toBe('Why?')
    expect(typed('question-own-text')).toBe('Purple')
    expect(checked(wrapper, 'question-own')).toEqual([true])
  })
})
