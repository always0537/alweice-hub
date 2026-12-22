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
import { holdEdit, type PackedEdit, restorePacked } from '../files/edit/handoff'
import { type FileTabEntry, fileTabEntry, putBackEntry } from '../files/fileTabs'
import { pathKey } from '../files/path'
import { placeOf } from '../files/renderedPlaces'
import { viewerKindOf } from '../files/viewers'
import { lockState } from '../lock'
import { session } from '../session'
import { insertTab, layout, restoreLayout, type Tab, tabKey, tabs, takeTab, type Target } from './tabs'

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

/** What is packed and not settled yet. */
const out = new Set<string>()
const sameKey = (tab: Tab) => (tab.kind === 'file' ? pathKey(tab.machine, tab.path) : tabKey(tab))

/**
 * Takes the tab out of this window and packs it. `null`, with nothing changed, when it is not open,
 * or was packed before and that is not settled yet.
 */
export async function packTab(key: string): Promise<Packed | null> {
  const tab = tabs.value.find((t) => tabKey(t) === key)
  if (!tab || out.has(sameKey(tab))) return null
  // Kept: it changes once the machine's OS is known.
  const mine = sameKey(tab)
  out.add(mine)
  const before = layout.value
  const parts = tab.kind === 'file' ? fileParts(tab) : conversationParts(tab)
  takeTab(key)
  const after = layout.value
  await nextTick()
  await parts.gone
  const pack: TabPack = { v: 1, tab: { ...tab }, ...parts.pack() }

  let settled = false
  const once = (end: () => void) => () => {
    if (settled) return
    settled = true
    out.delete(mine)
    end()
  }
  return {
    pack,
    keep: once(() => {
      // Signing out closed every tab, this one too.
      if (!session.signedIn) return
      parts.keep()
      if (layout.value === after) restoreLayout(before)
      else insertTab(tab, null)
    }),
    forget: once(() => parts.forget()),
  }
}

interface Parts {
  /** Settles once its view is gone. */
  gone: Promise<void>
  pack(): Partial<TabPack>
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
    keep() {
      // Locking forgets what was read of every file.
      if (!lockState.locked) putBackEntry(entry)
      held.keep()
    },
    forget: () => held.forget(),
  }
}

/**
 * Opens a tab packed by another window at `to` (`null`: in the current part), as it was there. One
 * that is open here already is gone to, and stays as it is.
 */
export function unpackTab(pack: TabPack, to: Target | null): void {
  const { tab } = pack
  if (!tabs.value.some((t) => sameKey(t) === sameKey(tab))) {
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
