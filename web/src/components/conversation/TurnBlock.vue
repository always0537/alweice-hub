<script setup lang="ts">
// One turn of a conversation, as `layoutTurns` laid it out. Folded: the user's message, a summary
// row of what the turn did, its notices, the final answer, and the turn's end slot. Open: the
// user's message, the summary row (to fold it again), then the middle (text, requests, tool calls
// alone, groups of tool calls), the notices and the answer in the order they came, and the end
// slot. With `flatten` (the turn has folded before and does not run), a middle that is one group
// and nothing else but thinking shows that group's items as rows of their own, without the
// group's row (PRD-16). The running turn has no summary row and never folds. A turn with nothing but thinking in
// the middle has no summary row either.
//
// The fold state is the conversation view's, which keeps it across re-reads: it passes whether
// this turn is folded and which groups are open, and hears the clicks (`toggle-turn`,
// `toggle-group` with the group's key).
//
// The agent's thinking is drawn only while `showThinking` (the turn runs, or it ended and waits
// for the reader to come back down before it folds); after that it is left out, folded or open,
// here and in the turn's groups (PRD-12 decision 22).
//
// The slot `end` (props: `turn`) is the last thing of the turn, folded or open, also while it
// runs; it is for the turn's changed files. What it holds goes inside the turn's list, as `<li>`.
import { computed } from 'vue'
import type { Item } from '../../api'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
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
  folded: boolean
  openGroups: ReadonlySet<number>
  /** Whether the turn's thinking is drawn. */
  showThinking: boolean
  /** Whether the turn has folded before: opened, a middle of one group shows its items as rows. */
  flatten: boolean
}>()

defineEmits<{ 'toggle-turn': []; 'toggle-group': [key: number] }>()

defineSlots<{ end(props: { turn: Turn }): unknown }>()

type Row = { type: 'item'; index: number } | Extract<Entry, { type: 'group' }>

/** What follows the summary row, in order. */
const rows = computed<Row[]>(() => {
  const { turn } = props
  const after: Row[] = [...turn.notices, ...turn.answer].map((index) => ({ type: 'item', index }))
  if (props.folded) return after
  const at = (row: Row) => (row.type === 'item' ? row.index : row.key)
  let middle: Row[] = turn.middle
  if (props.flatten) {
    const kept = turn.middle.filter(
      (e) => e.type === 'group' || props.items[e.index]?.type !== 'thinking',
    )
    if (kept.length === 1 && kept[0]!.type === 'group') {
      // Thinking among them stays, for the filter below.
      middle = turn.middle.flatMap<Row>((e) =>
        e.type === 'group' ? e.indexes.map((index) => ({ type: 'item' as const, index })) : [e],
      )
    }
  }
  const all = [...middle, ...after].sort((x, y) => at(x) - at(y))
  if (props.showThinking) return all
  return all.filter((row) => row.type !== 'item' || props.items[row.index]?.type !== 'thinking')
})
</script>

<template>
  <li
    class="flex min-w-0 flex-col"
    data-test="turn"
    :data-turn-key="turn.key"
    :data-folded="folded"
  >
    <ol class="flex flex-col gap-3">
      <ConversationItem
        v-if="turn.user !== null"
        :item="items[turn.user]!"
        :index="turn.user"
        :live="live"
      />
      <li v-if="!turn.running && turn.summary !== null" class="flex min-w-0 flex-col">
        <button
          type="button"
          class="group/row flex min-h-[26px] w-full items-center gap-2 rounded-md text-left text-[14px] focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none focus-visible:ring-inset"
          :aria-expanded="!folded"
          data-test="turn-summary"
          @click="$emit('toggle-turn')"
        >
          <Icon
            name="chevron"
            :size="13"
            class="shrink-0 text-faint transition-transform duration-150 motion-reduce:transition-none"
            :class="folded ? '' : 'rotate-90'"
          />
          <span class="min-w-0 truncate text-faint transition-colors duration-100 group-hover/row:text-fg">
            <span data-test="turn-text">{{ texts.turnSummary(turn.summary) }}</span>
            <template v-if="turn.summary.failed > 0">
              {{ ' ' }}<span class="text-error" data-test="turn-failed">{{ texts.failedCount(turn.summary.failed) }}</span>
            </template>
          </span>
        </button>
      </li>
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
