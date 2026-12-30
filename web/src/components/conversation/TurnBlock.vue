<script setup lang="ts">
import { computed } from 'vue'
import type { Item } from '../../api'
import ConversationItem from './ConversationItem.vue'
import ToolGroup from './ToolGroup.vue'
import type { Entry, Turn } from './turns'

const props = defineProps<{
  turn: Turn
  items: Item[]
  live: boolean
  streamingIndex: number | null
  openGroups: ReadonlySet<number>
  showThinking: boolean
}>()

defineEmits<{ 'toggle-group': [key: number] }>()

defineSlots<{ end(props: { turn: Turn }): unknown }>()

const rows = computed<Entry[]>(() => {
  const { entries } = props.turn
  if (props.showThinking) return entries
  return entries.filter((e) => e.type !== 'item' || props.items[e.index]?.type !== 'thinking')
})
</script>

<template>
  <li class="flex min-w-0 flex-col" data-test="turn" :data-turn-key="turn.key">
    <ol class="flex flex-col gap-3">
      <ConversationItem
        v-if="turn.user !== null"
        :item="items[turn.user]!"
        :index="turn.user"
        :live="live"
      />
      <template v-for="row in rows" :key="row.type === 'item' ? row.index : `g${row.key}`">
        <ConversationItem
          v-if="row.type === 'item'"
          :item="items[row.index]!"
          :index="row.index"
          :live="live"
          :streaming="row.index === streamingIndex"
        />
        <ToolGroup
          v-else
          :group="row"
          :items="items"
          :live="live"
          :open="openGroups.has(row.key)"
          :show-thinking="showThinking"
          @toggle="$emit('toggle-group', row.key)"
        />
      </template>
      <slot name="end" :turn="turn" />
    </ol>
  </li>
</template>
