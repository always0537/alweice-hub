import { describe, expect, it } from 'vitest'
import { conversationGone, goneNoticeAt, showGoneAt } from '../src/gone'
import { answer, open, router, sessionOf, settle, state, useFakeCore, wrapper } from './harness'

useFakeCore()

describe('gone.ts', () => {
  const notice = () => wrapper.find('[data-test=conversation-gone]')

  it('shows the notice until the address moves on', async () => {
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S1')], seq: 0, run: 'R' },
    })
    answer('GET /api/sessions/S1/items', 'pending')
    await open('/sessions/S1')
    expect(conversationGone.value).toBe(false)

    showGoneAt('/')
    await router.replace('/')
    await settle()
    expect(conversationGone.value).toBe(true)
    expect(notice().text()).toBe('That conversation no longer exists.')
    // Above the empty home page.
    const empty = wrapper.get('[data-test=empty]').element
    expect(
      notice().element.compareDocumentPosition(empty) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy()

    await router.push('/sessions/S1')
    await settle()
    expect(conversationGone.value).toBe(false)
    expect(goneNoticeAt.value).toBe(null)
    await router.push('/')
    await settle()
    expect(conversationGone.value).toBe(false)
    expect(notice().exists()).toBe(false)
  })

  it('every mounted App starts without a notice', async () => {
    answer('GET /api/auth/state', state(true, true))
    showGoneAt('/')
    await open('/')
    expect(goneNoticeAt.value).toBe(null)
    expect(notice().exists()).toBe(false)
  })
})
