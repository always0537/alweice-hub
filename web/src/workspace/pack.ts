// A tab with everything it shows, as plain data that can be sent to another window (PRD-42): where
// it is scrolled to, what is unfolded, View or Edit, and of a file being edited the words not
// saved and the undo history. What is typed in a conversation and not sent is in `localStorage`,
// which the windows share.
//
// The tab goes out of this window first and is packed then: its views store how they look only as
// they go. Whoever packed it says how it ended: `forget`, once the other window has it, or `keep`.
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
  /** Of the text; its lines count from 0. */
  scroll: FilePlace
  /** Of a Markdown file laid out; its lines count from 1. */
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
  /** Puts the tab back where it was. Only the first of `keep` and `forget` counts. */
  keep(): void
  /** The other window has the tab. */
  forget(): void
}

type FileOf = Tab & { kind: 'file' }

/** How long the address may take to leave a conversation before it is packed as it looked last. */
const LEAVE_MS = 1000

const plain = <T>(x: T): T => JSON.parse(JSON.stringify(x)) as T

/** The tabs packed and not settled yet, as they are by now: a file may be renamed meanwhile. */
const out = new Set<{ tab: Tab }>()
const sameKey = (tab: Tab) => (tab.kind === 'file' ? pathKey(tab.machine, tab.path) : tabKey(tab))
const isIn = (list: readonly Tab[], tab: Tab) => list.some((t) => sameKey(t) === sameKey(tab))

/**
 * Takes the tab out of this window and packs it. `null`, with nothing changed, when it is not open,
 * or was packed before and that is not settled yet.
 */
export async function packTab(key: string): Promise<Packed | null> {
  const tab = tabs.value.find((t) => tabKey(t) === key)
  if (!tab || isIn([...out].map((o) => o.tab), tab)) return null
  const mine = { tab }
  out.add(mine)
  const before = layout.value
  const parts = tab.kind === 'file' ? fileParts(tab) : conversationParts(tab)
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
      // Signing out closed every tab, this one too.
      if (!session.signedIn) return
      parts.keep()
      if (layout.value !== after || isIn(tabs.value, mine.tab)) insertTab(mine.tab, null)
      else restoreLayout(mine.tab === tab ? before : withTabChanged(before, key, mine.tab))
    }),
    forget: once(() => parts.forget()),
  }
}

interface Parts {
  /** Settles once its view is gone. */
  gone: Promise<void>
  pack(): Partial<TabPack>
  /** The file is at `path` by now. */
  moved(path: string): void
  keep(): void
  forget(): void
}

function conversationParts({ id, machine }: Tab & { kind: 'session' }): Parts {
  // Closed, one that has ended may go from the cache.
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

/** Whether the tab of the file shows it laid out. */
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
        // Each view has its own; the one of the view shown is what must not go to the line again.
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
      // Locking forgets what was read of every file.
      if (!lockState.locked) putBackEntry(entry)
      held.keep()
    },
    forget: () => held.forget(),
  }
}

const isNumbers = (x: unknown): x is number[] =>
  Array.isArray(x) && x.every((n) => typeof n === 'number')

/** `x` as a place whose lines count from `first`. */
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

/**
 * What another window sent, which may be of another version: `null` when it says no tab that can be
 * opened; of the rest, what cannot be read is left out.
 */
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

/**
 * Opens a tab packed by another window at `to` (`null`: in the current part), as it was there. One
 * that is open here already is gone to, and stays as it is. Does nothing with what is no packed tab.
 */
export function unpackTab(sent: TabPack, to: Target | null): void {
  const pack = readPack(sent)
  if (pack === null) return
  const { tab } = pack
  if (!isIn(tabs.value, tab)) {
    if (tab.kind === 'file') unpackFile(tab, pack)
    else if (pack.conversation) rememberUi(tab.id, tab.machine, pack.conversation)
  }
  // At once: what is kept of files without a tab is dropped with the next tick.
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
