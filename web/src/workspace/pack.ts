import { markRaw, nextTick } from 'vue'
import {
  type CachedConversation,
  conversationLeft,
  type ConversationUi,
  peekConversation,
  rememberUi,
} from '../conversations'
import { editOf } from '../files/edit/edits'
import { holdEdit, type PackedEdit, readPackedEdit, restorePacked } from '../files/edit/handoff'
import { type FileTabEntry, fileTabEntry, putBackEntry } from '../files/fileTabs'
import { movedPath, pathKey } from '../files/path'
import { placeOf } from '../files/renderedPlaces'
import { viewerKindOf } from '../files/viewers'
import { lockState } from '../lock'
import { session } from '../session'
import { asTab, fieldsOf } from './parts'
import {
  insertTab,
  layout,
  onFilesMoved,
  restoreLayout,
  type Tab,
  tabKey,
  tabs,
  takeTab,
  type Target,
  withTabChanged,
} from './tabs'

export type FilePlace = { line: number; offset: number } | null
interface PackedFile {
  scroll: FilePlace
  rendered: FilePlace
  lineShown: number | null
  encoding: string | null
}

export interface TabPack {
  v: 1
  tab: Tab
  conversation?: ConversationUi | null
  file?: PackedFile
  edit?: PackedEdit | null
}

export interface Packed {
  pack: TabPack
  keep(): void
  forget(): void
}

type FileOf = Tab & { kind: 'file' }

const LEAVE_MS = 1000

const plain = <T>(x: T): T => JSON.parse(JSON.stringify(x)) as T

const out = new Set<{ tab: Tab }>()
const sameKey = (tab: Tab) => (tab.kind === 'file' ? pathKey(tab.machine, tab.path) : tabKey(tab))
const isIn = (list: readonly Tab[], tab: Tab) => list.some((t) => sameKey(t) === sameKey(tab))

export async function packTab(key: string): Promise<Packed | null> {
  const tab = tabs.value.find((t) => tabKey(t) === key)
  if (!tab || isIn([...out].map((o) => o.tab), tab)) return null
  const mine = { tab }
  out.add(mine)
  const before = layout.value
  const parts = partsOf(tab)
  const stopFollowing = onFilesMoved((m, from, to) => {
    const { tab: now } = mine
    if (now.kind !== 'file' || now.machine !== m) return
    const path = movedPath(m, now.path, from, to)
    if (path === null) return
    mine.tab = { ...now, path }
    parts.moved(path)
  })
  takeTab(key)
  const after = layout.value
  await nextTick()
  await parts.gone
  const pack: TabPack = { v: 1, tab: { ...mine.tab }, ...parts.pack() }

  let settled = false
  const once = (end: () => void) => () => {
    if (settled) return
    settled = true
    out.delete(mine)
    stopFollowing()
    end()
  }
  return {
    pack,
    keep: once(() => {
      if (!session.signedIn) return
      parts.keep()
      if (layout.value !== after || isIn(tabs.value, mine.tab)) insertTab(mine.tab, null)
      else restoreLayout(mine.tab === tab ? before : withTabChanged(before, key, mine.tab))
    }),
    forget: once(() => parts.forget()),
  }
}

interface Parts {
  gone: Promise<void>
  pack(): Partial<TabPack>
  moved(path: string): void
  keep(): void
  forget(): void
}

function partsOf(tab: Tab): Parts {
  if (tab.kind === 'file') return fileParts(tab)
  return tab.kind === 'session' ? conversationParts(tab) : nothingToPack
}

const nothingToPack: Parts = {
  gone: Promise.resolve(),
  pack: () => ({}),
  moved() {},
  keep() {},
  forget() {},
}

function conversationParts({ id, machine }: Tab & { kind: 'session' }): Parts {
  const entry: CachedConversation | null = peekConversation(id, machine)
  let timer: ReturnType<typeof setTimeout>
  const late = new Promise<void>((resolve) => (timer = setTimeout(resolve, LEAVE_MS)))
  const gone = conversationLeft(id, machine).then(() => clearTimeout(timer))
  return {
    gone: Promise.race([gone, late]),
    pack: () => ({ conversation: entry?.ui ? plain(entry.ui) : null }),
    moved() {},
    keep() {
      if (entry?.ui) rememberUi(id, machine, entry.ui)
    },
    forget() {},
  }
}

const isRendered = (tab: FileOf) =>
  viewerKindOf(tab.path, 'text') === 'markdown' && tab.mode !== 'edit'

function fileParts(tab: FileOf): Parts {
  const { machine, path } = tab
  const entry: FileTabEntry = fileTabEntry(machine, path)
  const doc = editOf(machine, path)
  const held = holdEdit(machine, path)
  return {
    gone: Promise.resolve(),
    pack() {
      const { scroll, encoding } = entry
      const place = doc?.state ? placeOf(doc) : entry.rendered
      const file: PackedFile = {
        scroll,
        rendered: place?.scroll ?? null,
        lineShown: (isRendered(tab) ? place?.lineShown : entry.lineShown) ?? null,
        encoding,
      }
      return { file: plain(file), edit: held.pack() }
    },
    moved(to) {
      entry.path = to
      held.moved(to)
    },
    keep() {
      if (!lockState.locked) putBackEntry(entry)
      held.keep()
    },
    forget: () => held.forget(),
  }
}

const isNumbers = (x: unknown): x is number[] =>
  Array.isArray(x) && x.every((n) => typeof n === 'number')

function asPlace(x: unknown, first: number): FilePlace {
  const { line, offset } = fieldsOf(x) ?? {}
  if (!Number.isInteger(line) || (line as number) < first || !Number.isFinite(offset)) return null
  return { line: line as number, offset: offset as number }
}

function asFile(x: unknown): PackedFile | undefined {
  const f = fieldsOf(x)
  if (f === null) return undefined
  return {
    scroll: asPlace(f.scroll, 0),
    rendered: asPlace(f.rendered, 1),
    lineShown: Number.isInteger(f.lineShown) ? (f.lineShown as number) : null,
    encoding: typeof f.encoding === 'string' ? f.encoding : null,
  }
}

function asUi(x: unknown): ConversationUi | null {
  const u = fieldsOf(x)
  if (u === null || !isNumbers(u.openGroups) || !isNumbers(u.thinkingLater)) return null
  const { block, offset } = fieldsOf(u.anchor) ?? {}
  const ran = u.runningTurnAtLeave
  return {
    anchor: typeof block === 'string' && typeof offset === 'number' ? { block, offset } : null,
    openGroups: u.openGroups,
    thinkingLater: u.thinkingLater,
    runningTurnAtLeave: typeof ran === 'number' ? ran : null,
  }
}

function readPack(x: unknown): TabPack | null {
  const p = fieldsOf(x)
  const tab = asTab(p?.tab)
  if (p?.v !== 1 || tab === null) return null
  return {
    v: 1,
    tab,
    conversation: asUi(p.conversation),
    file: asFile(p.file),
    edit: readPackedEdit(p.edit),
  }
}

export function unpackTab(sent: TabPack, to: Target | null): void {
  const pack = readPack(sent)
  if (pack === null) return
  const { tab } = pack
  if (!isIn(tabs.value, tab)) {
    if (tab.kind === 'file') unpackFile(tab, pack)
    else if (tab.kind === 'session' && pack.conversation) {
      rememberUi(tab.id, tab.machine, pack.conversation)
    }
  }
  insertTab(tab, to)
}

function unpackFile({ machine, path }: FileOf, { file, edit }: TabPack): void {
  const doc = edit ? restorePacked(machine, path, edit) : null
  if (!file) return
  const { scroll, rendered, lineShown, encoding } = file
  const entry = fileTabEntry(machine, path)
  Object.assign(entry, { scroll, lineShown, encoding })
  const place = { scroll: rendered, lineShown }
  if (doc?.state) Object.assign(placeOf(doc), place)
  else if (rendered) entry.rendered = markRaw({ text: null, version: 0, ...place })
}
