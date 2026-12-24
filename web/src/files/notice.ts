// The result of a change to files (PRD-38 decisions 11 and 28), shown at the bottom of the files
// panel by `FileNotice.vue`: one line, one at a time (a new one replaces the one shown). All done
// goes after 5 seconds, a deletion after 10 with its Undo; anything that failed, was skipped or
// took another name stays until closed, with Details listing those items.
import { reactive } from 'vue'
import { texts } from '../texts'
import type { ItemError } from './manage'

export type NoticeAction = 'Deleted' | 'Copied' | 'Moved' | 'Uploaded' | 'Restored'
export interface NoticeItem {
  name: string
  error?: ItemError
  savedAs?: string
}
export interface NoticeResult {
  action: NoticeAction
  items: NoticeItem[]
  /** How many there were to do, when the rest was called off: more than `items` then. */
  total?: number
  undo?: () => void
}

/** A result that is not about changing items: its own sentence. */
export interface NoticeText {
  text: string
  failed: boolean
}

export const DONE_MS = 5000
export const DELETED_MS = 10_000

export interface Notice {
  text: string
  /** Whether an item failed: said at once to a screen reader. */
  failed: boolean
  /** The items Details lists, with why; empty for none (no Details). */
  details: { name: string; reason: string }[]
  undo: (() => void) | null
}

export const noticeState = reactive({ notice: null as Notice | null })

let timer: ReturnType<typeof setTimeout> | undefined

const REASONS: Record<string, () => string> = {
  IN_USE: () => texts.reasonInUse,
  PERMISSION_DENIED: () => texts.reasonDenied,
  DISK_FULL: () => texts.reasonDiskFull,
  ITEM_GONE: () => texts.reasonGone,
  SKIPPED_NEW_CONFLICT: () => texts.reasonSkippedNew,
}

/** Why an item failed, in PRD-38's words: the core's own message for a code not among them. */
export function errorReason(error: { code: string; message: string }): string {
  return REASONS[error.code]?.() ?? error.message
}

function reasonOf(item: NoticeItem): string {
  if (item.error) return errorReason(item.error)
  return texts.savedAs(item.savedAs ?? '')
}

/** Shows `result` in place of the notice shown. */
export function notify(result: NoticeResult | NoticeText): void {
  clearTimeout(timer)
  timer = undefined
  if ('text' in result) {
    noticeState.notice = { ...result, details: [], undo: null }
    if (!result.failed) timer = setTimeout(hideNotice, DONE_MS)
    return
  }
  const { action, items } = result
  const marked = items.filter((i) => i.error !== undefined || i.savedAs !== undefined)
  const failed = items.filter((i) => i.error !== undefined).length
  const ok = items.length - failed
  const total = Math.max(result.total ?? 0, items.length)
  let text: string
  if (marked.length > 0 || total > items.length) {
    text = texts.donePartly(action, ok, total, failed)
  } else if (items.length === 1) {
    text =
      action === 'Deleted'
        ? texts.deletedOne(items[0]!.name)
        : texts.doneOne(action, items[0]!.name)
  } else {
    text =
      action === 'Deleted' ? texts.deletedMany(items.length) : texts.doneMany(action, items.length)
  }
  const undo = action === 'Deleted' && result.undo && ok > 0 ? result.undo : null
  noticeState.notice = {
    text,
    failed: failed > 0,
    details: marked.map((i) => ({ name: i.name, reason: reasonOf(i) })),
    undo,
  }
  if (marked.length === 0) {
    timer = setTimeout(hideNotice, action === 'Deleted' ? DELETED_MS : DONE_MS)
  }
}

export function hideNotice(): void {
  clearTimeout(timer)
  timer = undefined
  noticeState.notice = null
}

/** The notice's Undo: called once, and the notice goes. */
export function undoNotice(): void {
  const undo = noticeState.notice?.undo
  hideNotice()
  undo?.()
}
