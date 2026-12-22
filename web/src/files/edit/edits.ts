// The editing state of every open file (PRD-40), one `EditDoc` for each, whatever shows it: views
// read it and hand it what the user types, and never ask the core themselves. It goes on without
// a view: a tab in the background is watched, and saved, as the one in front.
import { ChangeSet, Text } from '@codemirror/state'
import { type EffectScope, effectScope, markRaw, reactive, watch } from 'vue'
import type { MachineId } from '../../api'
import { machinesState } from '../../machines'
import { pathKey } from '../path'
import { watchStat } from '../watch'
import { cannotEdit, look, recover, reload } from './disk'
import { type EditDoc, entries, type Entry, findEntry, unsaved } from './entry'
import { reachOf } from './reach'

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
    text: () => doc.state?.doc.toString() ?? '',
    update(state, changes) {
      if (doc.phase !== 'ready' || doc.state === null || doc.readonly !== null) return
      if (!changes.empty) {
        e.changes = e.changes.compose(changes)
        e.touched = true
      }
      doc.state = markRaw(state)
    },
    retry: async () => {
      if (doc.phase === 'failed' || doc.phase === 'not-text') reload(e)
    },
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
    picked: null,
    touched: false,
    shown: false,
    size: 0,
    known: null,
    stat: null,
    gone: false,
    ask: false,
    asking: false,
    epoch: 0,
    reach: reachOf(m),
    stopWatch: () => {},
  }
  return e
}

function watchFile(e: Entry): void {
  e.stopWatch()
  // In this scope: what `watchStat` follows would end with the view that opened the file.
  e.stopWatch = scope!.run(() =>
    watchStat(e.machine, [e.path], (c) => {
      // That the machine went and came back is followed by itself (`reachChanged`).
      if (c.type !== 'changed') return
      e.stat = c.item
      look(e)
    }),
  )!
}

/** The editing state of file `path` on machine `m`; the same one for the same file. */
export function openEdit(m: MachineId, path: string): EditDoc {
  const found = findEntry(m, path)
  if (found) return found.doc
  start()
  const e = makeEntry(m, path)
  entries.set(pathKey(m, path), e)
  watchFile(e)
  if (e.reach === 'outdated') cannotEdit(e)
  else recover(e)
  return e.doc
}

/** The editing state of a file, if it was opened. */
export function editOf(m: MachineId, path: string): EditDoc | null {
  // `findEntry` looks past the reactive map: whoever asks here is told when a file is opened.
  void entries.size
  return findEntry(m, path)?.doc ?? null
}

function reachChanged(e: Entry): void {
  const now = reachOf(e.machine)
  const before = e.reach
  if (now === before) return
  e.reach = now
  // Nothing is watched on a Hub without file routes, and nothing says so once it has them.
  if (before === 'outdated') watchFile(e)
  if (now === 'outdated') {
    if (!unsaved(e)) cannotEdit(e)
  } else if (now === 'ok') {
    if (e.doc.readonly === 'outdated') reload(e)
    else recover(e)
  }
}

let scope: EffectScope | null = null

/** Follows the machines for as long as the page lives, not for the view that opened a file. */
function start(): void {
  if (scope) return
  scope = effectScope(true)
  scope.run(() => {
    watch(
      () =>
        `${machinesState.loaded} ${machinesState.list.map((x) => `${x.id}=${reachOf(x.id)}`).join()}`,
      () => {
        for (const e of [...entries.values()]) reachChanged(e)
      },
    )
  })
}

/** Forgets every file, as a page that was just loaded (tests). */
export function resetEdits(): void {
  for (const e of entries.values()) e.stopWatch()
  scope?.stop()
  scope = null
  entries.clear()
}
