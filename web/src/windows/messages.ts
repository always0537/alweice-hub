// What the Hub windows of this browser tell each other (PRD-42), over a BroadcastChannel: every
// message has a version, a type and the group of the window it is from. Pages of another version of
// the Hub may be open at the same time: what does not have the shape expected here is ignored.
import { isLater, type Loaded, openTalk, randomId, type Talk } from './ask'
import { me } from './me'

const CHANNEL = 'alweice-windows'

/** `to`, where there is one, is the window it is for. */
export type Message = { v: 1; type: string; group: string } & Record<string, unknown>

let talk: Talk | null = null
const listeners = new Map<string, Set<(m: Message) => void>>()

/** When this page was loaded, while it is asked whether an identity found is its own. */
let claim: (Loaded & { giveUp: () => void }) | null = null

/** When this page was loaded, while it is a new main window that asks for others. */
let arriving: Loaded | null = null

export const loadedNow = (): Loaded => ({ at: Date.now(), nonce: randomId() })

function asLoaded(x: unknown): Loaded | null {
  if (typeof x !== 'object' || x === null) return null
  const { at, nonce } = x as Record<string, unknown>
  return typeof at === 'number' && typeof nonce === 'string' ? { at, nonce } : null
}

function heard(data: unknown): void {
  const mine = me.value
  if (mine === null || typeof data !== 'object' || data === null) return
  const m = data as Message
  if (m.v !== 1 || typeof m.type !== 'string') return
  if (m.type === 'i-am') {
    // Whatever its group: the main window of another one answers too.
    if (typeof m.ask === 'string') talk?.answered(m.ask)
    return
  }
  if (m.type === 'mains') {
    const other = asLoaded(m.loaded)
    if (!mine.main || typeof m.ask !== 'string' || other === null) return
    // Of two that ask, the one loaded earlier is there for the other.
    if (arriving === null || isLater(other, arriving)) post('i-am', { ask: m.ask })
    return
  }
  if (m.group !== mine.group) return
  if (m.type === 'who-is') {
    if (typeof m.ask !== 'string' || m.id !== mine.id) return
    const other = m.loaded === undefined ? null : asLoaded(m.loaded)
    if (m.loaded !== undefined && other === null) return
    // Both being loaded: the one loaded later gives the identity up, and does not claim it here.
    if (claim && other && isLater(claim, other)) claim.giveUp()
    else post('i-am', { ask: m.ask })
    return
  }
  if (m.to !== undefined && m.to !== mine.id) return
  for (const fn of [...(listeners.get(m.type) ?? [])]) fn(m)
}

/** From now on this window answers; does nothing on phones and tablets. */
export function startMessages(): void {
  if (me.value !== null) talk ??= openTalk(CHANNEL, heard)
}

export function post(type: string, fields: Record<string, unknown> = {}): void {
  if (me.value !== null) talk?.post({ ...fields, v: 1, type, group: me.value.group })
}

/**
 * `fn` gets the messages of this type from this group's windows that are for this one or for all.
 * What else is in them is for `fn` to check. The function returned ends it.
 */
export function onMessage(type: string, fn: (m: Message) => void): () => void {
  const fns = listeners.get(type) ?? new Set()
  listeners.set(type, fns.add(fn))
  return () => fns.delete(fn)
}

/** Whether window `id` of this group (or of `group`) answers. */
export function isOpen(id: string, opts: { group?: string; ms?: number } = {}): Promise<boolean> {
  if (me.value === null || talk === null) return Promise.resolve(false)
  const group = opts.group ?? me.value.group
  return talk.askOthers((ask) => ({ v: 1, type: 'who-is', ask, group, id }), opts.ms)
}

/** Whether another window that was loaded earlier has this one's identity. */
export async function isTaken(loaded: Loaded): Promise<boolean> {
  if (me.value === null || talk === null) return false
  const { group, id } = me.value
  let givenUp = false
  claim = { ...loaded, giveUp: () => (givenUp = true) }
  const used = await talk.askOthers((ask) => ({ v: 1, type: 'who-is', ask, group, id, loaded }))
  claim = null
  return used || givenUp
}

/** Whether there is a main window, of any group, loaded earlier than this new one. */
export async function otherMains(loaded: Loaded): Promise<boolean> {
  if (me.value === null || talk === null) return false
  const { group } = me.value
  arriving = loaded
  const answered = await talk.askOthers((ask) => ({ v: 1, type: 'mains', ask, group, loaded }))
  arriving = null
  return answered
}

/** As a page that is closed (tests). */
export function stopMessages(): void {
  talk?.close()
  talk = null
  listeners.clear()
}
