<script setup lang="ts">
// One conversation in the sidebar: its status mark, title and time, then its agent's icon and
// name, or, out of its project (grouped by status, or pinned), its icon and where it is, and,
// last, how much runs in the background. The
// rename, delete and pin buttons sit beside the card's link, not inside it, so pressing them
// never opens the conversation. They show on hover or when focus is in the card, and can always
// be reached with Tab; the pin of a pinned card (filled, Unpin) always shows. Pinning waits for
// the core's `session.patch` to move the card; a refusal shows in the card until the next press.
// Rename puts a field over the title row, also out of the link; the field stays until the list
// has the new name, and a refusal shows in the card until the next rename. A card of a machine
// offline, or whose Hub's version does not match (PRD-33), is greyed: it still opens, and the
// conversation says why nothing can be sent. The card stays a link, for a new browser tab or window
// of its own; a plain click opens the conversation as a tab here instead of following it.
import { computed, ref, useTemplateRef } from 'vue'
import { ApiError, setPinned, Unreachable, type MachineId, type Session } from '../../api'
import { kindOf, sessionRoute, titleOf, type SessionStatus } from '../../sessions'
import { texts } from '../../texts'
import { ago } from '../../time'
import AgentLogo from '../ui/AgentLogo.vue'
import BackgroundCount from './BackgroundCount.vue'
import Icon from '../ui/Icon.vue'
import RenameField from '../ui/RenameField.vue'
import StatusMark from '../ui/StatusMark.vue'
import { useRename } from '../../useRename'
import { openSession } from '../../workspace/tabs'

const {
  session,
  machine = 'local',
  status,
  showWhere,
  where,
  selected,
  now,
  dimmed = false,
} = defineProps<{
  session: Session
  /** Where the link, pin, rename and delete go; this one unless given. */
  machine?: MachineId
  /** The session's status, from the sidebar's tree (`Card.status`). */
  status: SessionStatus
  /** Whether the second line shows where the conversation is instead of its agent's name: out
   *  of its project (`Card.showWhere`). */
  showWhere: boolean
  /** `project · branch`, from the tree (`Card.where`). */
  where: string
  selected: boolean
  /** The time the card's relative time counts from, in ms. */
  now: number
  /** Its machine is offline or its Hub's version does not match. */
  dimmed?: boolean
}>()
const emit = defineEmits<{ delete: [] }>()

/** Heard before the link's own click, which leaves alone one already taken care of. */
function open(e: MouseEvent) {
  if (e.button !== 0 || e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return
  e.preventDefault()
  openSession(machine, session.id)
}

const title = computed(() => titleOf(session))
const pinned = computed(() => session.pinnedAt !== null)

const pinning = ref(false)
const pinError = ref('')

/** Pins or unpins; the card moves once the core's `session.patch` arrives, not here. */
async function togglePin() {
  pinError.value = ''
  pinning.value = true
  try {
    await setPinned(session.id, !pinned.value, machine)
  } catch (e) {
    if (e instanceof ApiError) pinError.value = e.message
    // Unreachable: the app already says so.
    else if (!(e instanceof Unreachable)) throw e
  } finally {
    pinning.value = false
  }
}

const renameButton = useTemplateRef<HTMLButtonElement>('renameButton')
const rename = useRename(
  () => session.id,
  () => renameButton.value,
  () => machine,
)
const { editing: renaming, busy: renameBusy, error: renameError } = rename

const cardClass = computed(() => {
  if (selected) return 'border-accent bg-accent-tint shadow-[inset_3px_0_0_var(--accent)]'
  if (status === 'waiting') return 'border-waiting-border bg-rail-raise hover:border-waiting'
  return 'border-rail-line hover:border-line-strong hover:bg-rail-raise'
})

const titleClass = computed(() => {
  if (selected) return 'font-medium text-rail-fg'
  if (status === 'waiting') return 'font-medium text-rail-waiting-fg'
  if (status === 'ended') return 'text-rail-faint'
  return 'text-rail-fg'
})

// The buttons cover the time while they show: on hover or focus, and always on narrow screens.
// The time is at least as wide as the delete and pin buttons reach into the title row, and it
// widens by one button while all three show (on hover or focus, and on narrow screens), so the
// title never runs under them. A pinned card's pin always shows: its time makes room for it.
const btn =
  'absolute top-1.5 grid size-6 place-items-center rounded-md text-rail-muted hover:bg-rail-active disabled:cursor-wait'
const onHover =
  'opacity-0 group-focus-within:opacity-100 group-hover:opacity-100 focus-visible:opacity-100 max-md:opacity-100'
</script>

<template>
  <li class="group relative" :class="dimmed ? 'opacity-55' : ''" :data-offline="dimmed || undefined">
    <RouterLink
      :to="sessionRoute(machine, session.id)"
      class="flex w-full flex-col gap-1 rounded-lg border px-2.5 py-2 text-left text-[13px] transition-colors duration-100 motion-reduce:transition-none"
      :class="cardClass"
      :aria-current="selected ? 'page' : undefined"
      :data-state="session.state"
      :data-status="status"
      data-test="session"
      @click.capture="open"
    >
      <span class="flex w-full items-center gap-2">
        <StatusMark :status="status" />
        <span class="min-w-0 flex-1 truncate" :class="titleClass" data-test="session-title">{{
          title
        }}</span>
        <span
          class="min-w-10 shrink-0 text-right font-mono text-[11px] text-rail-faint group-focus-within:invisible group-hover:invisible max-md:mr-[4.625rem] md:group-focus-within:mr-[1.625rem] md:group-hover:mr-[1.625rem]"
          :class="[pinned ? 'mr-6' : '', renaming ? 'invisible' : '']"
          data-test="session-time"
          >{{ ago(session.updatedAt, now) }}</span
        >
      </span>
      <span
        class="flex w-full min-w-0 items-center gap-1.5 pl-[18px] text-[11.5px] text-rail-muted"
      >
        <AgentLogo :kind="kindOf(session.agentId, machine)" :size="12" class="text-rail-faint" />
        <span
          v-if="showWhere"
          class="min-w-0 truncate"
          :data-tip="session.cwd"
          data-test="session-where"
          >{{ where }}</span
        >
        <span v-else class="min-w-0 truncate" data-test="session-agent">{{
          session.agentName
        }}</span>
        <BackgroundCount :items="session.background ?? []" />
      </span>
    </RouterLink>
    <RenameField
      v-if="renaming"
      class="absolute top-1.5 right-[5.125rem] left-[calc(0.625rem+1px+18px)] h-6 rounded-md border border-line-strong bg-rail-raise px-1.5 text-[13px] text-rail-fg focus:border-accent focus:outline-none"
      :value="session.title"
      :placeholder="texts.untitledConversation"
      :busy="renameBusy"
      @save="rename.save"
      @cancel="rename.cancel"
    />
    <button
      ref="renameButton"
      type="button"
      :class="[btn, onHover, 'right-[3.625rem] hover:text-rail-fg']"
      :aria-label="texts.rename"
      :data-tip="texts.rename"
      :disabled="renameBusy"
      data-test="rename-session"
      @click="rename.start"
    >
      <Icon name="pencil" :size="13" />
    </button>
    <button
      type="button"
      :class="[btn, onHover, 'right-8 hover:text-error']"
      :aria-label="texts.deleteConversation(title)"
      :data-tip="texts.deleteConversation(title)"
      data-test="delete-session"
      @click="emit('delete')"
    >
      <Icon name="close" :size="13" />
    </button>
    <button
      type="button"
      :class="[btn, pinned ? 'text-rail-fg' : onHover, 'right-1.5 hover:text-rail-fg']"
      :aria-label="pinned ? texts.unpin : texts.pin"
      :data-tip="pinned ? texts.unpin : texts.pin"
      :disabled="pinning"
      data-test="pin-session"
      @click="togglePin"
    >
      <Icon :name="pinned ? 'pinFilled' : 'pin'" :size="13" />
    </button>
    <p
      v-if="pinError"
      class="px-2.5 pt-1 text-[11.5px] text-error"
      role="alert"
      data-test="pin-error"
    >
      {{ pinError }}
    </p>
    <p
      v-if="renameError"
      class="px-2.5 pt-1 text-[11.5px] text-error"
      role="alert"
      data-test="rename-error"
    >
      {{ renameError }}
    </p>
  </li>
</template>
