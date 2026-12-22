// What the tabs, and the page around them, need to know of the files being edited (PRD-40): which
// have words that are not going to be saved by themselves, and whether one may be closed.
import { computed, reactive } from 'vue'
import { tabKey, tabs, type Tab } from '../../workspace/tabs'
import { baseName } from '../path'
import { draftsRead } from './drafts'
import { type EditDoc, editOf } from './edits'

const docOf = (tab: Tab | null): EditDoc | null =>
  tab?.kind === 'file' ? editOf(tab.machine, tab.path) : null

/** The tab's file has words that need the user: they are not going to be saved by themselves. */
export const isStuck = (tab: Tab): boolean => docOf(tab)?.stuck ?? false

/** The tab shows a text that can go on being edited while nothing answers. */
export const hasText = (tab: Tab | null): boolean => (docOf(tab)?.state ?? null) !== null

/** The tab's file says itself that the Hub cannot be reached. */
export function saysNoHub(tab: Tab | null): boolean {
  const notice = docOf(tab)?.notice
  return notice?.kind === 'no-hub' || notice?.next?.kind === 'no-hub'
}

/** Words of an open file would be gone with the page: the browser cannot keep them. */
export const losesWords = (): boolean =>
  tabs.value.some((tab) => docOf(tab)?.notice?.kind === 'cannot-keep')

/** A file's tab about to be closed, whose words cannot be saved. */
interface Question {
  key: string
  name: string
  answer: (close: boolean) => void
}
const questions = reactive<Question[]>([])
/** The one asked now; one at a time. */
export const closeQuestion = computed(() => questions[0] ?? null)

let shown = false
/** `CloseQuestion` is there to ask, or not any more: what it was asking counts as cancelled. */
export function setAsking(on: boolean): void {
  shown = on
  if (!on) for (const q of [...questions]) q.answer(false)
}

function ask(tab: Tab & { kind: 'file' }): Promise<boolean> {
  // Locked, or the whole page cannot be reached: nobody would see it.
  if (!shown) return Promise.resolve(false)
  return new Promise((resolve) => {
    const question: Question = {
      key: tabKey(tab),
      name: baseName(tab.machine, tab.path),
      answer(close) {
        const at = questions.findIndex((q) => q.key === question.key)
        if (at >= 0) questions.splice(at, 1)
        resolve(close)
      },
    }
    questions.push(question)
  })
}

/** Takes back what is asked about a tab that went by itself meanwhile (its machine removed). */
export function dropGoneQuestions(): void {
  const open = new Set(tabs.value.map(tabKey))
  for (const q of [...questions]) if (!open.has(q.key)) q.answer(false)
}

/** Saves the file of a tab being closed; when that cannot be done, the user is asked. */
export async function mayClose(tab: Tab): Promise<boolean> {
  if (tab.kind !== 'file') return true
  // Closed right after the page was loaded: there may be words of it that nobody saw yet.
  await draftsRead()
  const doc = docOf(tab)
  while (doc !== null && docOf(tab) === doc) {
    if (!(await doc.flush())) return docOf(tab) !== doc || ask(tab)
    // Typed while that was saved: not on the disk yet.
    if (doc.status === null || doc.status === 'saved') break
  }
  return true
}
