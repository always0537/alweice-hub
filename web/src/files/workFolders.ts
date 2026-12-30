import { reactive } from 'vue'
import type { MachineId, Session } from '../api'
import { sessionsOf, titleOf } from '../sessions'
import { isUnder } from './panel'
import { pathKey } from './path'
import { provideConfirmWorkFolders } from './treeActions'

export const workFoldersAsk = reactive({
  chats: null as { title: string; working: boolean }[] | null,
})
let answerAsk: ((yes: boolean) => void) | null = null

export function answerWorkFolders(yes: boolean): void {
  const answer = answerAsk
  answerAsk = null
  workFoldersAsk.chats = null
  answer?.(yes)
}

function chatsIn(m: MachineId, paths: string[]): Session[] {
  return (sessionsOf(m).sessions ?? []).filter((s) =>
    paths.some((p) => pathKey(m, s.cwd) === pathKey(m, p) || isUnder(m, s.cwd, p)),
  )
}

export function confirmWorkFolders(m: MachineId, paths: string[]): Promise<boolean> {
  const chats = chatsIn(m, paths)
  if (chats.length === 0) return Promise.resolve(true)
  answerWorkFolders(false)
  workFoldersAsk.chats = chats.map((s) => ({ title: titleOf(s), working: s.turnRunning }))
  return new Promise((resolve) => (answerAsk = resolve))
}

provideConfirmWorkFolders(confirmWorkFolders)
