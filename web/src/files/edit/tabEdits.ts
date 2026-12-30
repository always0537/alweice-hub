import { computed, reactive } from 'vue'
import { tabKey, tabs, type Tab } from '../../workspace/tabs'
import { baseName } from '../path'
import { draftsRead } from './drafts'
import { type EditDoc, editOf } from './edits'

const docOf = (tab: Tab | null): EditDoc | null =>
  tab?.kind === 'file' ? editOf(tab.machine, tab.path) : null

export const isStuck = (tab: Tab): boolean => docOf(tab)?.stuck ?? false

export const hasText = (tab: Tab | null): boolean => (docOf(tab)?.state ?? null) !== null

export function saysNoHub(tab: Tab | null): boolean {
  const notice = docOf(tab)?.notice
  return notice?.kind === 'no-hub' || notice?.next?.kind === 'no-hub'
}

export const losesWords = (): boolean =>
  tabs.value.some((tab) => docOf(tab)?.notice?.kind === 'cannot-keep')

interface Question {
  key: string
  name: string
  answer: (close: boolean) => void
}
const questions = reactive<Question[]>([])
export const closeQuestion = computed(() => questions[0] ?? null)

let shown = false
export function setAsking(on: boolean): void {
  shown = on
  if (!on) for (const q of [...questions]) q.answer(false)
}

function ask(tab: Tab & { kind: 'file' }): Promise<boolean> {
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

export function dropGoneQuestions(): void {
  const open = new Set(tabs.value.map(tabKey))
  for (const q of [...questions]) if (!open.has(q.key)) q.answer(false)
}

export async function mayClose(tab: Tab): Promise<boolean> {
  if (tab.kind !== 'file') return true
  await draftsRead()
  const doc = docOf(tab)
  while (doc !== null && docOf(tab) === doc) {
    if (!(await doc.flush())) return docOf(tab) !== doc || ask(tab)
    if (doc.status === null || doc.status === 'saved') break
  }
  return true
}
