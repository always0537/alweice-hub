import { computed, shallowReactive, shallowRef, watch, type Ref } from 'vue'
import {
  ApiError,
  listExisting,
  type CommandSpec,
  type ExistingSession,
  type MachineId,
  type Session,
} from '../../api'
import { parseWebCommand } from '../../commands'
import { listedAs, openEarlier, type EarlierList, type EarlierRow } from '../../earlier'
import { session } from '../../session'
import { titleOf } from '../../sessions'
import { texts } from '../../texts'

interface Options {
  machine: Readonly<Ref<MachineId>>
  current: Readonly<Ref<Session | null>>
  shownKey: Readonly<Ref<string>>
  text: Ref<string>
  commands: Readonly<Ref<CommandSpec[] | null>>
  writable: Readonly<Ref<boolean>>
  error: Ref<string>
}

export function useEarlier(o: Options) {
  const command = computed(() => {
    const typed = parseWebCommand(o.text.value, o.commands.value)
    return typed?.name === 'resume' ? typed : null
  })
  const closed = shallowRef(false)
  watch([o.text, o.shownKey], () => (closed.value = false))

  const openFor = computed(() =>
    command.value && !closed.value && o.writable.value && session.phase === 'ready'
      ? o.shownKey.value
      : null,
  )

  type Read = { key: string } & ({ sessions: ExistingSession[] } | { failed: string })
  const read = shallowRef<Read | null>(null)
  let reads = 0
  watch(
    openFor,
    async (key) => {
      const mine = ++reads
      read.value = null
      const s = o.current.value
      if (key === null || !s) return
      let now: Read
      try {
        now = { key, sessions: await listExisting(s.agentId, s.cwd, o.machine.value, s.id) }
      } catch (e) {
        if (!(e instanceof ApiError)) return
        now = { key, failed: e.message }
      }
      if (mine === reads) read.value = now
    },
    { flush: 'post' },
  )

  function rowOf(found: ExistingSession, s: Session): EarlierRow {
    const known = listedAs(o.machine.value, s.agentId, found.agentSessionId)
    return {
      id: found.agentSessionId,
      title: known ? titleOf(known) : found.title || texts.untitledConversation,
      time: found.updatedAt === null ? '' : new Date(found.updatedAt * 1000).toLocaleString(),
      inSidebar: known !== null,
    }
  }

  const opening = shallowReactive(new Set<string>())

  const list = computed<EarlierList | null>(() => {
    const s = o.current.value
    const key = openFor.value
    if (key === null || !s) return null
    const busy = opening.has(key)
    const says = (text: string, error = false) => ({ rows: [], status: { text, error }, busy })
    const got = read.value
    if (got?.key !== key) return says(texts.lookingForEarlier)
    if ('failed' in got) return says(texts.listConversationsFailed(s.agentName, got.failed), true)
    const others = got.sessions.filter((found) => found.agentSessionId !== s.agentSessionId)
    if (others.length === 0) return says(texts.noEarlier(s.agentName, s.cwd))
    const wanted = (command.value?.args ?? '').toLowerCase()
    const rows = others
      .map((found) => rowOf(found, s))
      .filter((row) => row.title.toLowerCase().includes(wanted))
    return rows.length === 0 ? says(texts.noMatchingEarlier) : { rows, status: null, busy }
  })

  async function pick(agentSessionId: string) {
    const s = o.current.value
    const key = o.shownKey.value
    if (!s || opening.has(key)) return
    const stillShown = () => key === o.shownKey.value
    opening.add(key)
    o.error.value = ''
    try {
      await openEarlier(o.machine.value, s, agentSessionId, () => {
        if (stillShown()) o.text.value = ''
      })
    } catch (e) {
      if (e instanceof ApiError && stillShown()) o.error.value = e.message
    } finally {
      opening.delete(key)
    }
  }

  return { list, pick, close: () => (closed.value = true) }
}
