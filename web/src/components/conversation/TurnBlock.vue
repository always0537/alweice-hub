<script setup lang="ts">
// One turn of a conversation, as `layoutTurns` laid it out: the user's message, then everything
// else in the order it came (text, requests, mid-turn and unsent messages, tool calls alone, groups
// of tool calls, notices, the answer), then the turn's end slot. Nothing folds when the turn ends
// (PRD-18 decision 1); only consecutive tool calls fold, into a group.
//
// Which groups are open is the conversation view's, which keeps it across re-reads and switches:
// it passes the open groups and hears the clicks (`toggle-group` with the group's key).
//
// The agent's thinking is drawn only while `showThinking` (the turn runs, or it ended and waits
// for the reader to come back down); after that it is left out, here and in the turn's groups
// (PRD-12 decision 22, PRD-18 decision 3).
//
// The slot `end` (props: `turn`) is the last thing of the turn, also while it runs; it is for the
// turn's changed files. What it holds goes inside the turn's list, as `<li>`.
import { computed } from 'vue'
import type { Item } from '../../api'
import ConversationItem from './ConversationItem.vue'
import ToolGroup from './ToolGroup.vue'
import type { Entry, Turn } from './turns'

const props = defineProps<{
  turn: Turn
  items: Item[]
  /** Whether the conversation runs. */
  live: boolean
  /** The item whose answer is still coming, if any. */
  streamingIndex: number | null
  openGroups: ReadonlySet<number>
  /** Whether the turn's thinking is drawn. */
  showThinking: boolean
}>()

defineEmits<{ 'toggle-group': [key: number] }>()

defineSlots<{ end(props: { turn: Turn }): unknown }>()

/** What follows the user's message, in order. */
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
