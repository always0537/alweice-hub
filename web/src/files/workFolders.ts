// Asking before changing a folder a chat works in (PRD-38 decision 20): deleting, renaming or
// moving it, or a folder it is in. Only the chats of the machine whose files change; the page
// already has their folders and whether each is working, so the core is not asked.
import { reactive } from 'vue'
import type { MachineId, Session } from '../api'
import { sessionsOf, titleOf } from '../sessions'
import { isUnder } from './panel'
import { pathKey } from './path'
import { provideConfirmWorkFolders } from './treeActions'

/** The question while it is asked: the chats it names. `WorkFoldersAsk` shows it. */
export const workFoldersAsk = reactive({
  chats: null as { title: string; working: boolean }[] | null,
})
let answerAsk: ((yes: boolean) => void) | null = null

/** Answers the question asked (its buttons, or it going away). */
export function answerWorkFolders(yes: boolean): void {
  const answer = answerAsk
  answerAsk = null
  workFoldersAsk.chats = null
  answer?.(yes)
}

/** The chats of machine `m` working in one of `paths` or in a folder inside one. */
function chatsIn(m: MachineId, paths: string[]): Session[] {
  return (sessionsOf(m).sessions ?? []).filter((s) =>
    paths.some((p) => pathKey(m, s.cwd) === pathKey(m, p) || isUnder(m, s.cwd, p)),
  )
}

/** Whether `paths` on machine `m` may be changed: asked first when a chat works in one. */
export function confirmWorkFolders(m: MachineId, paths: string[]): Promise<boolean> {
  const chats = chatsIn(m, paths)
  if (chats.length === 0) return Promise.resolve(true)
  answerWorkFolders(false)
  workFoldersAsk.chats = chats.map((s) => ({ title: titleOf(s), working: s.turnRunning }))
  return new Promise((resolve) => (answerAsk = resolve))
}

provideConfirmWorkFolders(confirmWorkFolders)
