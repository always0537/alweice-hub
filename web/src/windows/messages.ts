import { isLater, type Loaded, openTalk, randomId, type Talk } from './ask'
import { me } from './me'

const CHANNEL = 'alweice-windows'

export type Message = { v: 1; type: string; group: string } & Record<string, unknown>

let talk: Talk | null = null
const listeners = new Map<string, Set<(m: Message) => void>>()

let claim: (Loaded & { giveUp: () => void }) | null = null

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
    if (typeof m.ask === 'string') talk?.answered(m.ask)
    return
  }
  if (m.type === 'mains') {
    const other = asLoaded(m.loaded)
    if (!mine.main || typeof m.ask !== 'string' || other === null) return
    if (arriving === null || isLater(other, arriving)) post('i-am', { ask: m.ask })
    return
  }
  if (m.group !== mine.group) return
  if (m.type === 'who-is') {
    if (typeof m.ask !== 'string' || m.id !== mine.id) return
    const other = m.loaded === undefined ? null : asLoaded(m.loaded)
    if (m.loaded !== undefined && other === null) return
    if (claim && other && isLater(claim, other)) claim.giveUp()
    else post('i-am', { ask: m.ask })
    return
  }
  if (m.to !== undefined && m.to !== mine.id) return
  for (const fn of [...(listeners.get(m.type) ?? [])]) fn(m)
}

export function startMessages(): void {
  if (me.value !== null) talk ??= openTalk(CHANNEL, heard)
}

export function post(type: string, fields: Record<string, unknown> = {}): void {
  if (me.value !== null) talk?.post({ ...fields, v: 1, type, group: me.value.group })
}

export function onMessage(type: string, fn: (m: Message) => void): () => void {
  const fns = listeners.get(type) ?? new Set()
  listeners.set(type, fns.add(fn))
  return () => fns.delete(fn)
}

export function isOpen(id: string, opts: { group?: string; ms?: number } = {}): Promise<boolean> {
  if (me.value === null || talk === null) return Promise.resolve(false)
  const group = opts.group ?? me.value.group
  return talk.askOthers((ask) => ({ v: 1, type: 'who-is', ask, group, id }), opts.ms)
}

export async function isTaken(loaded: Loaded): Promise<boolean> {
  if (me.value === null || talk === null) return false
  const { group, id } = me.value
  let givenUp = false
  claim = { ...loaded, giveUp: () => (givenUp = true) }
  const used = await talk.askOthers((ask) => ({ v: 1, type: 'who-is', ask, group, id, loaded }))
  claim = null
  return used || givenUp
}

export async function otherMains(loaded: Loaded): Promise<boolean> {
  if (me.value === null || talk === null) return false
  const { group } = me.value
  arriving = loaded
  const answered = await talk.askOthers((ask) => ({ v: 1, type: 'mains', ask, group, loaded }))
  arriving = null
  return answered
}

export function stopMessages(): void {
  talk?.close()
  talk = null
  listeners.clear()
}
