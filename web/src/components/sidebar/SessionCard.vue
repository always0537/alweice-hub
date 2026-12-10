<script setup lang="ts">
// One conversation in the sidebar: its status mark, title and time, then its agent's icon and
// name, or, out of its project (grouped by status, or pinned), its icon and where it is. The delete
// button sits beside the card's link, not inside it, so pressing it never opens the conversation;
// it shows on hover or when focus is in the card, and can always be reached with Tab.
import { computed } from 'vue'
import type { Session } from '../../api'
import { kindOf, titleOf, type SessionStatus } from '../../sessions'
import { texts } from '../../texts'
import { ago } from '../../time'
import AgentLogo from '../ui/AgentLogo.vue'
import Icon from '../ui/Icon.vue'
import StatusMark from '../ui/StatusMark.vue'

const { session, status, showWhere, where, selected, now } = defineProps<{
  session: Session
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
}>()
const emit = defineEmits<{ delete: [] }>()

const title = computed(() => titleOf(session))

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
</script>

<template>
  <li class="group relative">
    <RouterLink
      :to="`/sessions/${encodeURIComponent(session.id)}`"
      class="flex w-full flex-col gap-1 rounded-lg border px-2.5 py-2 text-left text-[13px] transition-colors duration-100 motion-reduce:transition-none"
      :class="cardClass"
      :aria-current="selected ? 'page' : undefined"
      :data-state="session.state"
      :data-status="status"
      data-test="session"
    >
      <span class="flex w-full items-center gap-2">
        <StatusMark :status="status" />
        <span class="min-w-0 flex-1 truncate" :class="titleClass" data-test="session-title">{{
          title
        }}</span>
        <span
          class="shrink-0 font-mono text-[11px] text-rail-faint group-focus-within:invisible group-hover:invisible max-md:mr-6"
          data-test="session-time"
          >{{ ago(session.updatedAt, now) }}</span
        >
      </span>
      <span
        class="flex w-full min-w-0 items-center gap-1.5 pl-[18px] text-[11.5px] text-rail-muted"
      >
        <AgentLogo :kind="kindOf(session.agentId)" :size="12" class="text-rail-faint" />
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
      </span>
    </RouterLink>
    <button
      type="button"
      class="absolute top-1.5 right-1.5 grid size-6 place-items-center rounded-md text-rail-muted opacity-0 group-focus-within:opacity-100 group-hover:opacity-100 hover:bg-rail-active hover:text-error focus-visible:opacity-100 max-md:opacity-100"
      :aria-label="texts.deleteConversation(title)"
      :data-tip="texts.deleteConversation(title)"
      data-test="delete-session"
      @click="emit('delete')"
    >
      <Icon name="close" :size="13" />
    </button>
  </li>
</template>
