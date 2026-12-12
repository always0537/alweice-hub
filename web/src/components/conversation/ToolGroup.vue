<script setup lang="ts">
// Two or more consecutive tool calls (with the requests between them) as one row: what they did,
// the calls that failed in red, and while the turn runs the call that is running on the right.
// It starts folded; opened, it shows each call's card in order. Folded, the cards are not
// rendered at all, so a failed card opens only once the group is opened. The group's state is
// the conversation view's: it says whether the group is open and hears the row's click. The
// agent's thinking between the calls is drawn only while `showThinking` (as its turn says).
import { computed } from 'vue'
import type { Item } from '../../api'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import ConversationItem from './ConversationItem.vue'
import { toolVerb } from './tools'
import type { Entry } from './turns'

const props = defineProps<{
  group: Extract<Entry, { type: 'group' }>
  items: Item[]
  /** Whether the conversation runs. */
  live: boolean
  open: boolean
  /** Whether the thinking between the calls is drawn. */
  showThinking: boolean
}>()

/** The items drawn when open. */
const shown = computed(() =>
  props.showThinking
    ? props.group.indexes
    : props.group.indexes.filter((i) => props.items[i]?.type !== 'thinking'),
)

defineEmits<{ toggle: [] }>()

/** The call that is running: its verb and target, or its title for a tool without a kind. */
const current = computed(() => {
  if (props.group.current === null) return null
  const item = props.items[props.group.current]
  if (item?.type !== 'tool') return null
  const verb = toolVerb(item.kind ?? null)
  if (verb === null) return item.title
  return item.target ? `${verb} ${item.target}` : verb
})
</script>

<template>
  <li class="flex min-w-0 flex-col" data-test="group" :data-group-key="group.key">
    <button
      type="button"
      class="group/row flex min-h-[26px] w-full items-center gap-2 rounded-md text-left text-[14px] focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none focus-visible:ring-inset"
      :aria-expanded="open"
      data-test="group-summary"
      @click="$emit('toggle')"
    >
      <Icon
        name="chevron"
        :size="13"
        class="shrink-0 text-faint transition-transform duration-150 motion-reduce:transition-none"
        :class="open ? 'rotate-90' : ''"
      />
      <span class="min-w-0 truncate text-faint transition-colors duration-100 group-hover/row:text-fg">
        <span data-test="group-text">{{ texts.groupSummary(group.summary) }}</span>
        <template v-if="group.summary.failed > 0">
          {{ ' ' }}<span class="text-error" data-test="group-failed">{{ texts.failedCount(group.summary.failed) }}</span>
        </template>
      </span>
      <span
        v-if="current !== null"
        class="ml-auto flex min-w-0 shrink items-center gap-1.5 pl-2 text-[13px] text-faint"
        data-test="group-current"
      >
        <span class="min-w-0 truncate">{{ current }}</span>
        <span class="mark mark-working shrink-0" role="img" :aria-label="texts.toolRunning" />
      </span>
    </button>
    <ol v-if="open" class="mt-1 flex flex-col gap-3 border-l border-line pl-3">
      <ConversationItem
        v-for="i in shown"
        :key="i"
        :item="items[i]!"
        :index="i"
        :live="live"
      />
    </ol>
  </li>
</template>
