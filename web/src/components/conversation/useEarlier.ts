// The earlier conversations `/resume` offers over the field to write in (PRD-48). Open while what
// is typed is that command, until Escape closes it for that text; read once each time it opens, and
// what is typed after the command only filters what was read. The core is given the conversation
// shown, whose running agent it can ask.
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
  /** The conversation shown. */
  current: Readonly<Ref<Session | null>>
  /** Tells it from every other one, of any machine. */
  shownKey: Readonly<Ref<string>>
  /** What is in the field. */
  text: Ref<string>
  commands: Readonly<Ref<CommandSpec[] | null>>
  /** Whether the field is there. */
  writable: Readonly<Ref<boolean>>
  /** Shown under the field: why the picked one could not be opened. */
  error: Ref<string>
}

export function useEarlier(o: Options) {
  const command = computed(() => {
    const typed = parseWebCommand(o.text.value, o.commands.value)
    return typed?.name === 'resume' ? typed : null
  })
  // Closed with Escape, until the text changes or another conversation is shown.
  const closed = shallowRef(false)
  watch([o.text, o.shownKey], () => (closed.value = false))

  // The conversation the list is open for. Not while the core cannot be reached: it is read again
  // once it can.
  const openFor = computed(() =>
    command.value && !closed.value && o.writable.value && session.phase === 'ready'
      ? o.shownKey.value
      : null,
  )

  // `key`: the conversation it was read for, as another one may be shown by now.
  type Read = { key: string } & ({ sessions: ExistingSession[] } | { failed: string })
  const read = shallowRef<Read | null>(null)
  let reads = 0
  // After the page is updated: by then the field holds what belongs to the conversation shown.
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
        // Not reached: the app shows that itself.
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

  // The conversations one was picked in that is not open yet.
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

  /** Opens the one picked in place of, or beside, the conversation shown. */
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
