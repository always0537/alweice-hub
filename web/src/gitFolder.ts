import { computed, watch } from 'vue'
import type { MachineId, SessionFolder } from './api'
import { machineGone } from './files/panel'
import { panelState } from './files/panes'
import { gitBarred } from './git'
import { machinesState } from './machines'
import { sessionsOf } from './sessions'
import { texts } from './texts'
import { askedConversation, type ConversationRef, forgetAsked } from './workspace/rightView'

export type GitFolder =
  | { state: 'found'; machine: MachineId; folder: string }
  | { state: 'waiting' }
  | { state: 'none'; why: string }

watch(() => panelState.owner, forgetAsked, { flush: 'sync' })

function conversationOf(owner: string | null): ConversationRef | null {
  if (owner === null) return null
  const cut = owner.indexOf('/')
  return { machine: owner.slice(0, cut), id: owner.slice(cut + 1) }
}

const isGone = ({ machine, id }: ConversationRef): boolean =>
  machineGone(machine) || sessionsOf(machine).sessions?.some((s) => s.id === id) === false

export const currentConversation = computed(() => conversationOf(panelState.owner))

export const conversationInGit = computed(() => {
  const asked = askedConversation.value
  return asked === null || isGone(asked) ? currentConversation.value : asked
})

const none = (why: string): GitFolder => ({ state: 'none', why })

function whyNotInGit({ kind, gitError, missing }: SessionFolder): GitFolder {
  if (missing) return none(texts.folderNotFound)
  if (kind === 'plain') return none(texts.folderNotInGit)
  return gitError === null ? { state: 'waiting' } : none(texts.cantReadGitWhy(gitError))
}

export function gitFolderOf(at: ConversationRef | null): GitFolder {
  if (at === null || machineGone(at.machine)) return none(texts.noConversationForGit)
  if (at.machine !== 'local' && !machinesState.loaded) return { state: 'waiting' }
  const barred = gitBarred(at.machine)
  if (barred !== null) return none(barred)
  const { sessions } = sessionsOf(at.machine)
  if (sessions === null) return { state: 'waiting' }
  const session = sessions.find((s) => s.id === at.id)
  if (session === undefined) return none(texts.noConversationForGit)
  const { kind } = session.folder
  if (kind !== 'main' && kind !== 'worktree') return whyNotInGit(session.folder)
  return { state: 'found', machine: at.machine, folder: session.cwd }
}
