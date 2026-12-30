import { ChangeSet, Text } from '@codemirror/state'
import { type EffectScope, effectScope, markRaw, onScopeDispose, reactive, watch } from 'vue'
import type { MachineId } from '../../api'
import { lockState, onBeforeLock } from '../../lock'
import { machinesState } from '../../machines'
import { session } from '../../session'
import { tabs } from '../../workspace/tabs'
import { movedPath, pathKey } from '../path'
import { watchStat } from '../watch'
import { hubBack, resetAway, setHubDown, tunePoll } from './away'
import { cannotEdit, look, recover, reload } from './disk'
import { type Draft, draftHooks } from './draftHooks'
import {
  addChanges,
  type EditDoc,
  entries,
  type Entry,
  findEntry,
  hasNoWords,
  isKept,
  refresh,
  showDraft,
  textOf,
  unsaved,
} from './entry'
import { hub, reachOf } from './reach'
import {
  convertToUtf8,
  discard,
  flush,
  keepMine,
  reopenWith,
  retrySave,
  saveAgain,
  saveLeaving,
  saveTo,
  stopTimer,
  theirs,
  typed,
  useTheirs,
} from './save'

export { type EditDoc, editHistory } from './entry'
export type { Notice } from './notice'

function makeEntry(m: MachineId, path: string): Entry {
  const doc = reactive({
    phase: 'loading',
    readonly: null,
    state: null,
    rev: 0,
    encoding: 'utf-8',
    eol: 'lf',
    status: null,
    notice: null,
    stuck: false,
    theirsHash: null,
    text: () => doc.state?.doc.toString() ?? '',
    update(state, changes) {
      if (doc.phase !== 'ready' || doc.state === null || doc.readonly !== null) return
      if (changes.empty) {
        doc.state = markRaw(state)
        return
      }
      addChanges(e, state, changes)
      refresh(e)
      typed(e)
    },
    flush: () => flush(e),
    retry: async () => {
      if (doc.phase === 'failed' || doc.phase === 'not-text') reload(e)
      else await retrySave(e)
    },
    theirs: () => theirs(e),
    keepMine: (seen) => keepMine(e, seen),
    useTheirs: () => useTheirs(e),
    saveAgain: () => saveAgain(e),
    convertToUtf8: () => convertToUtf8(e),
    reopenWith: (encoding) => reopenWith(e, encoding),
    discard: () => discard(e),
  } satisfies EditDoc as EditDoc) as EditDoc
  const e: Entry = {
    machine: m,
    path,
    doc,
    base: Text.empty,
    baseHash: '',
    bom: false,
    readable: true,
    changes: ChangeSet.empty(0),
    sents: [],
    running: null,
    timer: undefined,
    failure: null,
    discarded: null,
    refusedAt: null,
    failedAt: null,
    unread: null,
    unreadAt: null,
    attempt: null,
    theirs: null,
    picked: null,
    touched: false,
    shown: false,
    size: 0,
    known: null,
    stat: null,
    gone: false,
    away: null,
    kept: true,
    finding: false,
    draft: null,
    heldBack: false,
    found: Promise.resolve(),
    told: null,
    inTab: false,
    held: false,
    ask: false,
    asking: null,
    epoch: 0,
    reach: reachOf(m),
    stopWatch: () => {},
  }
  return e
}

function watchFile(e: Entry): void {
  e.stopWatch()
  if (lockState.locked || e.held) return
  // In this scope: a watch made while a component is set up would stop with that component.
  e.stopWatch = scope!.run(() =>
    watchStat(
      e.machine,
      [e.path],
      (c) => {
        if (c.type !== 'changed') return
        e.stat = c.item
        look(e)
      },
      { every: true },
    ),
  )!
}

export function openEdit(m: MachineId, path: string): EditDoc {
  const found = findEntry(m, path)
  if (found) return found.doc
  const e = addEntry(m, path)
  e.found = begin(e)
  return e.doc
}

function addEntry(m: MachineId, path: string): Entry {
  start()
  if (entries.size === 0) {
    hub.down = session.phase === 'unreachable'
    hub.held = false
  }
  const e = makeEntry(m, path)
  entries.set(pathKey(m, path), e)
  e.inTab = openInTabs().has(pathKey(m, path))
  noteReach(e)
  watchFile(e)
  return e
}

async function begin(e: Entry): Promise<void> {
  const hooks = draftHooks()
  const outdated = () => e.reach === 'outdated'
  if (outdated()) {
    cannotEdit(e)
  } else if (hooks === null) {
    beginWith(e, null)
  } else {
    e.finding = true
    const draft = await hooks.find(e.machine, e.path)
    e.finding = false
    if (!isKept(e)) return
    if (outdated()) cannotEdit(e, draft !== null)
    else beginWith(e, draft)
  }
}

function beginWith(e: Entry, draft: Draft | null, whole = false): void {
  e.heldBack = false
  if (draft !== null) {
    if (draft.base === null) e.draft = draft
    if (draft.base === null || showDraft(e, textOf(draft.base), draft)) {
      e.picked = draft.picked ? draft.encoding : null
      e.touched = true
      if (whole) e.readable = null
      e.told = []
      e.ask = true
    }
  }
  refresh(e)
  recover(e)
  tunePoll()
}

export function restoreEdit(
  m: MachineId,
  path: string,
  draft: Draft,
  { whole = false } = {},
): EditDoc {
  const found = findEntry(m, path)
  if (found) {
    if (found.doc.readonly === 'outdated') cannotEdit(found, true)
    return found.doc
  }
  const e = addEntry(m, path)
  if (e.reach === 'outdated') cannotEdit(e, true)
  else beginWith(e, draft, whole)
  return e.doc
}

export function editOf(m: MachineId, path: string): EditDoc | null {
  // Read for Vue: `findEntry` looks past the reactive map, so nothing else tracks it.
  void entries.size
  return findEntry(m, path)?.doc ?? null
}

export function stuckOn(m: MachineId): number {
  return [...entries.values()].filter((e) => e.machine === m && e.doc.stuck).length
}

interface Moving {
  key: string
  e: Entry
  path: string
  inTheWay: Entry | null
}

function movingOf(m: MachineId, from: string, to: string): Moving[] {
  const newPath = (e: Entry) => (e.machine === m ? movedPath(m, e.path, from, to) : null)
  return [...entries].flatMap(([key, e]) => {
    const path = newPath(e)
    if (path === null) return []
    const there = findEntry(m, path)
    const inTheWay = there && newPath(there) === null && hasOwnWords(there) ? there : null
    return [{ key, e, path, inTheWay }]
  })
}
const isHidden = (e: Entry) => e.draft !== null || e.heldBack
const hasOwnWords = (e: Entry) => isHidden(e) || (unsaved(e) && !hasNoWords(e))

export async function saveBeforeRetarget(m: MachineId, from: string, to: string): Promise<void> {
  await Promise.all(
    [...entries.values()].filter((e) => e.machine === m && e.finding).map((e) => e.found),
  )
  await Promise.all(
    movingOf(m, from, to).map(({ e, path, inTheWay }) => (inTheWay ? saveTo(e, path) : null)),
  )
}

export function retargetEdits(m: MachineId, from: string, to: string): void {
  const moving = movingOf(m, from, to).filter(({ e, inTheWay }) => {
    if (inTheWay === null || unsaved(e) || isHidden(e)) return true
    drop(e)
    inTheWay.ask = true
    look(inTheWay)
    return false
  })
  for (const t of tabs.value) {
    if (t.kind !== 'file' || t.machine !== m || findEntry(m, t.path)) continue
    const path = movedPath(m, t.path, from, to)
    if (path !== null) draftHooks()?.moved(m, t.path, path)
  }
  for (const { key } of moving) entries.delete(key)
  for (const { e, path } of moving) {
    const replaced = findEntry(m, path)
    if (replaced) drop(replaced)
    const old = e.path
    e.path = path
    entries.set(pathKey(m, path), e)
    e.epoch++
    e.stat = null
    if (e.gone) {
      e.gone = false
      e.attempt = null
      e.known = null
      e.ask = true
    }
    draftHooks()?.moved(m, old, path)
    watchFile(e)
    refresh(e)
    look(e)
  }
}

export function drop(e: Entry, leaveDraft = false): void {
  const key = pathKey(e.machine, e.path)
  if (!isKept(e)) return
  entries.delete(key)
  e.stopWatch()
  stopTimer(e)
  if (!leaveDraft) draftHooks()?.cleared(e.machine, e.path)
  tunePoll()
}

export const openInTabs = () =>
  new Set(tabs.value.flatMap((t) => (t.kind === 'file' ? [pathKey(t.machine, t.path)] : [])))

function followTabs(): void {
  const open = openInTabs()
  for (const e of [...entries.values()]) {
    if (open.has(pathKey(e.machine, e.path))) e.inTab = true
    else if (e.inTab && !e.held) drop(e)
  }
}

function noteReach(e: Entry): void {
  if (e.reach === 'offline' || e.reach === 'incompatible') e.away = e.reach
  else if (e.reach === 'outdated' && unsaved(e)) e.away = 'offline'
}

function reachChanged(e: Entry): void {
  if (e.held) return
  const now = reachOf(e.machine)
  const before = e.reach
  if (now === before) return
  e.reach = now
  noteReach(e)
  refresh(e)
  if (before === 'outdated') watchFile(e)
  if (now === 'outdated') {
    if (!unsaved(e)) cannotEdit(e)
    else look(e)
  } else if (now === 'ok') {
    if (e.doc.readonly === 'outdated') {
      e.doc.phase = 'loading'
      e.doc.readonly = null
      if (!e.finding) e.found = begin(e)
    } else {
      recover(e)
    }
  }
}

export function hold(e: Entry): void {
  e.held = true
  e.epoch++
  e.stopWatch()
  stopTimer(e)
}

export function release(e: Entry): void {
  e.held = false
  watchFile(e)
  refresh(e)
  reachChanged(e)
  recover(e)
}

let scope: EffectScope | null = null

function leave(): void {
  for (const e of [...entries.values()]) saveLeaving(e)
}

const hidden = () => {
  if (document.visibilityState === 'hidden') leave()
}

function start(): void {
  if (scope) return
  scope = effectScope(true)
  scope.run(() => {
    window.addEventListener('pagehide', leave)
    document.addEventListener('visibilitychange', hidden)
    const stopBeforeLock = onBeforeLock(leave)
    onScopeDispose(() => {
      window.removeEventListener('pagehide', leave)
      document.removeEventListener('visibilitychange', hidden)
      stopBeforeLock()
    })
    watch(
      () =>
        [
          machinesState.loaded,
          ...machinesState.order,
          ...machinesState.list.map((x) => `${x.id}=${reachOf(x.id)}`),
        ].join(),
      () => {
        for (const e of [...entries.values()]) {
          if (
            e.machine !== 'local' &&
            machinesState.loaded &&
            !machinesState.order.includes(e.machine)
          ) {
            drop(e)
          } else {
            reachChanged(e)
          }
        }
        tunePoll()
      },
    )
    watch(tabs, followTabs)
    watch(
      () => [session.signedIn, lockState.locked] as const,
      ([signedIn, locked], [wasSignedIn, wasLocked]) => {
        if (wasSignedIn && !signedIn) {
          for (const e of [...entries.values()]) drop(e)
        } else if (locked && !wasLocked) {
          for (const e of entries.values()) e.stopWatch()
          tunePoll()
        } else if (!locked && wasLocked) {
          for (const e of entries.values()) watchFile(e)
          hubBack()
        }
      },
    )
    watch(
      () => session.phase,
      (phase, before) => {
        if (phase === 'unreachable') setHubDown(true)
        else if (before === 'unreachable') hubBack()
      },
    )
  })
}

export function resetEdits(): void {
  for (const e of entries.values()) {
    e.stopWatch()
    stopTimer(e)
  }
  scope?.stop()
  scope = null
  entries.clear()
  resetAway()
}
