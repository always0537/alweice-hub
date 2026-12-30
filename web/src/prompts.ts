import { computed, effectScope, onScopeDispose, reactive, watch } from 'vue'
import { ApiError, isAnswered, type MachineId, reasonOf, request } from './api'
import { type StatItem, timeoutOf } from './files/api'
import { pathKey } from './files/path'
import { watchStat } from './files/watch'
import { machinesState } from './machines'
import {
  forgetPromptDraft,
  keepPromptDrafts,
  keepPromptMachines,
  PROMPT_DRAFTS_KEY,
  type PromptDraft,
  promptDraftsCleared,
  promptDraftsOf,
  savePromptDraft,
} from './promptDrafts'
import { toFull, toShown } from './promptText'
import { texts } from './texts'

export interface PromptFile {
  id: string
  name: string
  path: string
  linkTo: string | null
  state: 'ok' | 'unreadable' | 'folder_missing'
  error: string | null
  size: number | null
  mtime: number | null
  content: string | null
  hash: string | null
  maxBytes: number | null
  instead: string | null
  overrides: boolean | null
  sharedWith: string[]
}

export interface PromptItem extends PromptFile {
  text: string
  dirty: boolean
  changedOutside: boolean
}

export type Relation = 'same' | 'different' | 'empty' | 'unreadable'

interface Replaced {
  id: string
  content: string | null
  draft: PromptDraft | null
  hash: string | null
  sharedWith: string[]
}

export interface CopyRecord {
  readonly targets: readonly Replaced[]
}

export interface CopyOutcome {
  source: string | null
  targets: { id: string; error: string | null }[]
  record: CopyRecord | null
}

export interface Prompts {
  readonly list: readonly PromptItem[]
  readonly loading: boolean
  readonly loadError: string | null
  readonly busy: 'saving' | 'copying' | 'undoing' | null
  retry(): void
  edit(id: string, text: string): void
  revert(id: string): void
  loadTheirs(id: string): void
  keepMine(id: string): Promise<string | null>
  save(id: string): Promise<string | null>
  copy(from: string, to: string[]): Promise<CopyOutcome>
  undoCopy(record: CopyRecord): Promise<{ id: string; error: string }[]>
  relation(from: string, to: string): Relation
}

type Written = { file: PromptFile } | { error: string; changed: boolean }

interface MachinePrompts {
  m: MachineId
  users: number
  state: {
    files: PromptFile[]
    loaded: boolean
    loadError: string | null
    busy: Prompts['busy']
    drafts: Record<string, PromptDraft>
    writing: string[]
  }
  writes: number
  shown: number
  reading: Promise<PromptFile[] | null> | null
  next: Promise<PromptFile[] | null> | null
  stopFollowing: (() => void) | null
}

const machines = new Map<MachineId, MachinePrompts>()

function promptsOf(m: MachineId): MachinePrompts {
  let mp = machines.get(m)
  if (!mp) {
    mp = {
      m,
      users: 0,
      state: reactive({
        files: [],
        loaded: false,
        loadError: null,
        busy: null,
        drafts: {},
        writing: [],
      }),
      writes: 0,
      shown: 0,
      reading: null,
      next: null,
      stopFollowing: null,
    }
    machines.set(m, mp)
  }
  return mp
}

export function resetPrompts(): void {
  for (const mp of machines.values()) mp.stopFollowing?.()
  machines.clear()
}

const fileOf = (mp: MachinePrompts, id: string) => mp.state.files.find((file) => file.id === id)

const shownOf = (file: PromptFile) => toShown(file.content ?? '')

const fulls = new WeakMap<PromptItem, string | null>()

export function fullOf(item: PromptItem): string | null {
  if (!item.dirty) return item.content
  let full = fulls.get(item)
  if (full === undefined) fulls.set(item, (full = toFull(item.content, item.text)))
  return full
}

function putDraft(mp: MachinePrompts, id: string, draft: PromptDraft) {
  mp.state.drafts[id] = draft
  savePromptDraft(mp.m, id, draft)
}

function dropDraft(mp: MachinePrompts, id: string) {
  delete mp.state.drafts[id]
  forgetPromptDraft(mp.m, id)
}

function settle(mp: MachinePrompts) {
  for (const file of mp.state.files) {
    if (file.state !== 'ok' || mp.state.writing.includes(file.id)) continue
    if (mp.state.drafts[file.id]?.text === shownOf(file)) dropDraft(mp, file.id)
  }
}

function followDrafts(mp: MachinePrompts) {
  const { drafts } = mp.state
  const now = promptDraftsOf(mp.m)
  let isWritten = false
  for (const id of new Set([...Object.keys(drafts), ...now.keys()])) {
    const before = drafts[id]
    const after = now.get(id)
    if (!after || after.base !== (before ? before.base : (fileOf(mp, id)?.hash ?? null))) {
      isWritten = true
    } else if (after.text !== before?.text) {
      drafts[id] = after
    }
  }
  if (!isWritten) return
  mp.writes++
  void read(mp)
}

function read(mp: MachinePrompts): Promise<PromptFile[] | null> {
  if (mp.reading) {
    mp.next ??= mp.reading.then(() => {
      mp.next = null
      return read(mp)
    })
    return mp.next
  }
  const reading = readNow(mp).finally(() => (mp.reading = null))
  mp.reading = reading
  return reading
}

async function readNow(mp: MachinePrompts): Promise<PromptFile[] | null> {
  for (;;) {
    const { writes } = mp
    let files: PromptFile[]
    try {
      const res = await request('GET', '/api/agents/prompts', undefined, timeoutOf(mp.m), {
        machine: mp.m,
        apiErrors: true,
        quiet: mp.state.loaded,
      })
      files = ((await res.json()) as { prompts: PromptFile[] }).prompts
    } catch (e) {
      if (!mp.state.loaded && mp.users > 0) mp.state.loadError = reasonOf(e)
      return null
    }
    if (writes !== mp.writes) continue
    if (mp.users > 0) show(mp, files)
    return files
  }
}

function show(mp: MachinePrompts, files: PromptFile[]) {
  mp.shown++
  keepPromptDrafts(
    mp.m,
    files.map((file) => file.id),
  )
  Object.assign(mp.state, {
    files,
    loaded: true,
    loadError: null,
    drafts: Object.fromEntries(promptDraftsOf(mp.m)),
  })
  settle(mp)
}

function isNews(mp: MachinePrompts, item: StatItem): boolean {
  const key = pathKey(mp.m, item.path)
  const isIt = (path: string | null) => path !== null && pathKey(mp.m, path) === key
  return mp.state.files.some(
    (file) =>
      (isIt(file.path) &&
        ((item.size ?? null) !== file.size || (item.mtime ?? null) !== file.mtime)) ||
      (isIt(file.instead) &&
        (file.overrides ? item.kind === 'missing' : item.kind === 'file')),
  )
}

function followFiles(mp: MachinePrompts, paths: string[]): () => void {
  const seen = new Set<string>()
  return watchStat(mp.m, paths, (change) => {
    if (change.type === 'offline') return
    if (change.type === 'changed') {
      const key = pathKey(mp.m, change.item.path)
      const isFirst = !seen.has(key)
      seen.add(key)
      if (isFirst && !isNews(mp, change.item)) return
    }
    void read(mp)
  })
}

function follow(mp: MachinePrompts) {
  const scope = effectScope(true)
  scope.run(() => {
    const paths = computed(() => [
      ...new Set(
        mp.state.files.flatMap((file) =>
          [file.path, file.linkTo, file.instead].filter((path) => path !== null),
        ),
      ),
    ])
    watch(
      () => paths.value.join('\0'),
      (_, __, onCleanup) => {
        if (paths.value.length > 0) onCleanup(followFiles(mp, paths.value))
      },
    )
    watch(
      () => (machinesState.loaded ? machinesState.order.join('\n') : null),
      (order) => {
        if (order !== null) keepPromptMachines(machinesState.order)
      },
      { immediate: true },
    )
  })
  const onStorage = (e: StorageEvent) => {
    if (e.key === PROMPT_DRAFTS_KEY || e.key === null) followDrafts(mp)
  }
  window.addEventListener('storage', onStorage)
  mp.stopFollowing = () => {
    scope.stop()
    window.removeEventListener('storage', onStorage)
  }
}

async function put(
  mp: MachinePrompts,
  id: string,
  base: string | null,
  content: string | null,
): Promise<Written> {
  const { shown } = mp
  try {
    const path = `/api/agents/${encodeURIComponent(id)}/prompt`
    const res = await request('PUT', path, { base, content }, timeoutOf(mp.m), {
      machine: mp.m,
      quiet: true,
      apiErrors: true,
    })
    const { prompt } = (await res.json()) as { prompt: PromptFile }
    mp.writes++
    if (mp.shown !== shown) void read(mp)
    return { file: prompt }
  } catch (e) {
    mp.writes++
    const code = e instanceof ApiError ? e.code : null
    const changed = code === 'CHANGED'
    if (changed || !isAnswered(e)) {
      const file = (await read(mp))?.find((file) => file.id === id)
      if (file?.state === 'ok' && file.content === content) return { file }
    } else if (code === 'NOT_FOUND' || code === 'FOLDER_MISSING') {
      await read(mp)
    }
    return { error: reasonOf(e), changed }
  }
}

function showWritten(mp: MachinePrompts, file: PromptFile) {
  const { content, hash, size, mtime } = file
  mp.state.files = mp.state.files.map((old) => {
    if (old.id === file.id) return file
    if (!file.sharedWith.includes(old.id)) return old
    return { ...old, state: 'ok', error: null, content, hash, size, mtime }
  })
}

async function write(
  mp: MachinePrompts,
  id: string,
  base: string | null,
  content: string | null,
  typed: string | undefined,
): Promise<Written> {
  const cleared = promptDraftsCleared()
  const written = await put(mp, id, base, content)
  if ('error' in written || promptDraftsCleared() !== cleared) return written
  const { file } = written
  showWritten(mp, file)
  const now = promptDraftsOf(mp.m).get(id) ?? mp.state.drafts[id]
  if (now && now.text !== typed && now.text !== shownOf(file)) {
    putDraft(mp, id, { text: now.text, base: file.hash })
  } else {
    dropDraft(mp, id)
  }
  return written
}

async function during<T>(
  mp: MachinePrompts,
  busy: NonNullable<Prompts['busy']>,
  ids: string[],
  work: () => Promise<T>,
): Promise<T> {
  Object.assign(mp.state, { busy, writing: ids })
  try {
    return await work()
  } finally {
    Object.assign(mp.state, { busy: null, writing: [] })
    settle(mp)
  }
}

async function saveDraft(mp: MachinePrompts, id: string): Promise<Written | null> {
  const file = fileOf(mp, id)
  const draft = mp.state.drafts[id]
  if (!draft || file?.state !== 'ok') return null
  return write(mp, id, draft.base, toFull(file.content, draft.text), draft.text)
}

async function save(mp: MachinePrompts, id: string): Promise<string | null> {
  if (mp.state.busy !== null) return null
  const written = await during(mp, 'saving', [id], () => saveDraft(mp, id))
  return written && 'error' in written ? written.error : null
}

async function copy(mp: MachinePrompts, from: string, to: string[]): Promise<CopyOutcome> {
  const nothing = (source: string | null) => ({ source, targets: [], record: null })
  const source = fileOf(mp, from)
  if (!source || mp.state.busy !== null) return nothing(null)
  if (itemOf(mp, source).changedOutside) return nothing(texts.promptChangedOutside)
  const targets = to.flatMap((id) => fileOf(mp, id) ?? [])
  const drafts = promptDraftsOf(mp.m)

  return during(mp, 'copying', [from, ...to], async () => {
    const saved = await saveDraft(mp, from)
    if (saved && 'error' in saved) return nothing(saved.error)
    const { content } = saved ? saved.file : source
    const outcome: CopyOutcome['targets'] = []
    const replaced: Replaced[] = []
    for (const target of targets) {
      const { id } = target
      const draft = drafts.get(id) ?? null
      const { content: before } = fileOf(mp, id) ?? target
      const written = await write(mp, id, target.hash, content, draft?.text)
      if ('error' in written) {
        outcome.push({ id, error: written.changed ? texts.promptJustChanged : written.error })
        continue
      }
      outcome.push({ id, error: null })
      const { hash, sharedWith } = written.file
      replaced.push({ id, content: before, draft, hash, sharedWith })
    }
    const record = replaced.length > 0 ? { targets: replaced } : null
    return { source: null, targets: outcome, record }
  })
}

async function undoCopy(
  mp: MachinePrompts,
  { targets }: CopyRecord,
): Promise<{ id: string; error: string }[]> {
  if (mp.state.busy !== null) return []
  const cleared = promptDraftsCleared()
  const ids = targets.map((target) => target.id)
  return during(mp, 'undoing', ids, async () => {
    const errors = new Map<string, string | null>()
    for (const { id, content, draft, hash, sharedWith } of targets) {
      const twin = sharedWith.find((other) => errors.has(other))
      let error = twin === undefined ? null : errors.get(twin)!
      if (twin === undefined) {
        const written = await write(mp, id, hash, content, undefined)
        if ('error' in written) {
          error = written.changed ? texts.promptChangedAfterCopy : written.error
        }
      }
      errors.set(id, error)
      const isFree = !promptDraftsOf(mp.m).has(id) && promptDraftsCleared() === cleared
      if (error === null && draft && isFree) putDraft(mp, id, draft)
    }
    return [...errors].flatMap(([id, error]) => (error === null ? [] : [{ id, error }]))
  })
}

export function leftToUndo(
  record: CopyRecord,
  failed: { id: string; error: string }[],
): CopyRecord | null {
  const again = failed.filter(({ error }) => error !== texts.promptChangedAfterCopy)
  const targets = record.targets.filter(({ id }) => again.some((other) => other.id === id))
  return targets.length > 0 ? { targets } : null
}

function relation(from: PromptItem | undefined, to: PromptItem | undefined): Relation {
  if (!from || to?.state !== 'ok') return 'unreadable'
  if (fullOf(from) === to.content) return 'same'
  return shownOf(to) === '' ? 'empty' : 'different'
}

function edit(mp: MachinePrompts, id: string, text: string) {
  const file = fileOf(mp, id)
  if (file?.state !== 'ok') return
  const draft = mp.state.drafts[id]
  if (text === (draft?.text ?? shownOf(file))) return
  putDraft(mp, id, { text, base: draft ? draft.base : file.hash })
  settle(mp)
}

function revert(mp: MachinePrompts, id: string) {
  const file = fileOf(mp, id)
  if (file && mp.state.writing.includes(id)) edit(mp, id, shownOf(file))
  else dropDraft(mp, id)
}

function itemOf(mp: MachinePrompts, file: PromptFile): PromptItem {
  const draft = mp.state.drafts[file.id]
  return {
    ...file,
    text: draft?.text ?? shownOf(file),
    dirty: draft !== undefined,
    changedOutside:
      draft !== undefined &&
      file.state === 'ok' &&
      draft.base !== file.hash &&
      !mp.state.writing.includes(file.id),
  }
}

export function usePrompts(m: MachineId): Prompts {
  const mp = promptsOf(m)
  const { state } = mp
  mp.users++
  if (mp.users === 1) {
    follow(mp)
    state.drafts = Object.fromEntries(promptDraftsOf(m))
    void read(mp)
  }
  onScopeDispose(() => {
    mp.users--
    if (mp.users > 0) return
    mp.stopFollowing?.()
    mp.stopFollowing = null
    Object.assign(state, { files: [], loaded: false, loadError: null, drafts: {} })
  })

  const list = computed(() => state.files.map((file) => itemOf(mp, file)))
  return {
    get list() {
      return list.value
    },
    get loading() {
      return !state.loaded && state.loadError === null
    },
    get loadError() {
      return state.loadError
    },
    get busy() {
      return state.busy
    },
    retry() {
      state.loadError = null
      void read(mp)
    },
    edit: (id, text) => edit(mp, id, text),
    revert: (id) => revert(mp, id),
    loadTheirs: (id) => revert(mp, id),
    async keepMine(id) {
      const file = fileOf(mp, id)
      const draft = state.drafts[id]
      if (state.busy !== null || !file || !draft) return null
      putDraft(mp, id, { ...draft, base: file.hash })
      return save(mp, id)
    },
    save: (id) => save(mp, id),
    copy: (from, to) => copy(mp, from, to),
    undoCopy: (record) => undoCopy(mp, record),
    relation: (from, to) =>
      relation(
        list.value.find((item) => item.id === from),
        list.value.find((item) => item.id === to),
      ),
  }
}
