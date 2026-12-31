<script setup lang="ts">
import { computed } from 'vue'
import type { Item } from '../../api'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import ConversationItem from './ConversationItem.vue'
import { toolTarget } from './team'
import { toolVerb } from './tools'
import type { Entry } from './turns'

const props = defineProps<{
  group: Extract<Entry, { type: 'group' }>
  items: Item[]
  live: boolean
  open: boolean
  showThinking: boolean
}>()

const shown = computed(() =>
  props.showThinking
    ? props.group.indexes
    : props.group.indexes.filter((i) => props.items[i]?.type !== 'thinking'),
)

defineEmits<{ toggle: [] }>()

const current = computed(() => {
  if (props.group.current === null) return null
  const item = props.items[props.group.current]
  if (item?.type !== 'tool') return null
  const verb = toolVerb(item)
  if (verb === null) return item.title
  const target = toolTarget(item)
  return target ? `${verb} ${target}` : verb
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
