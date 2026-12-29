<script setup lang="ts">
// One entry of a conversation as V1 shows it: the user's own words as they were typed, under the
// pictures (PRD-51) and the names of the files (PRD-70) sent with them (without words, no empty
// bubble), a message of another
// session (PRD-57) on the other side under where it came from, as plain text too, the
// agent's answer as Markdown (with a cursor while it is still coming), a tool card, a request
// that ended with the answer picked, the agent's thinking as a folded row (ThinkingRow), and the
// Hub's own notices (interrupted, failed) as one small centered line, and a compaction as a
// divider (PRD-21). A picture an agent showed (a picture card that succeeded with an id, PRD-24)
// is a PictureCard; a running, failed or id-less one is a tool card like any other. Only answers
// go through Markdown; everything else is text.
import { computed } from 'vue'
import type { Item, ToolItem } from '../../api'
import { splitFiles } from '../../messageFiles'
import { texts } from '../../texts'
import Markdown from '../ui/Markdown.vue'
import CompactionDivider from './CompactionDivider.vue'
import MailSource from './MailSource.vue'
import ThinkingRow from './ThinkingRow.vue'
import PictureCard from './PictureCard.vue'
import SentFiles from './SentFiles.vue'
import SentPictures from './SentPictures.vue'
import ToolCard from './ToolCard.vue'

const props = defineProps<{
  item: Item
  /** Whether the conversation runs. */
  live: boolean
  /** Whether this answer, or this thinking, is still coming. */
  streaming?: boolean
  /** Its position in the conversation's items (`data-index`). */
  index?: number
}>()

/** What the user typed and the files named; another session's message stays as it came. */
const own = computed(() => {
  const item = props.item
  if (item.type !== 'user') return { typed: '', paths: [] }
  return item.mail ? { typed: item.text, paths: [] } : splitFiles(item.text)
})

const small = 'text-[12px] text-faint'

type Shown = ToolItem & { picture: { id: string; path: string; title: string | null } }
/** The picture to show: a picture card that succeeded with an id; `null` for anything else. */
const picture = computed<Shown | null>(() => {
  const item = props.item
  if (item.type !== 'tool' || item.kind !== 'picture' || item.ok !== true) return null
  return typeof item.picture?.id === 'string' ? (item as Shown) : null
})
</script>

<template>
  <li :data-item="item.type" :data-index="index" data-test="item" class="flex min-w-0 flex-col">
    <div
      v-if="item.type === 'user'"
      class="my-1 flex max-w-[80%] flex-col gap-1 part-narrow:max-w-[92%]"
      :class="item.mail ? 'items-start self-start' : 'items-end self-end'"
      :data-test="item.mail ? 'mail' : undefined"
    >
      <MailSource v-if="item.mail" :mail="item.mail" />
      <SentPictures v-if="item.pictures?.length" :ids="item.pictures" />
      <SentFiles v-if="own.paths.length > 0" :paths="own.paths" searched />
      <!-- No whitespace around the text: pre-wrap would show it -->
      <p
        v-if="own.typed !== '' || !(item.pictures?.length || own.paths.length)"
        class="rounded-xl border border-line bg-surface px-3.5 py-2.5 text-[14px] leading-[1.6] break-words whitespace-pre-wrap text-fg"
        data-test="item-text"
        data-find
      >{{ own.typed }}</p>
      <span v-if="item.sent === false" :class="small" data-test="not-sent">{{ texts.notSent }}</span>
    </div>
    <div
      v-else-if="item.type === 'assistant'"
      class="min-w-0 text-[14px] leading-[1.7] break-words text-fg"
      data-test="item-text"
    >
      <Markdown :text="item.text" :streaming="streaming" />
    </div>
    <PictureCard
      v-else-if="picture"
      :key="picture.picture.id"
      :tool="picture"
      :index="index"
      :live="live"
    />
    <ToolCard v-else-if="item.type === 'tool'" :tool="item" :index="index" :live="live" />
    <div
      v-else-if="item.type === 'request'"
      class="flex items-center gap-3 rounded-lg border border-line bg-surface px-3 py-2 text-[13.5px]"
      :data-kind="item.kind"
      data-test="answered-request"
    >
      <span class="min-w-0 flex-1 break-words whitespace-pre-wrap text-fg-2" data-test="request-title" :data-find="item.label === null ? undefined : ''">{{ item.title }}</span>
      <span v-if="item.label !== null" class="shrink-0 font-medium text-fg" data-test="request-label" data-find>{{ item.label }}</span>
      <span v-else :class="['shrink-0', small]" data-test="request-cancelled">{{ texts.cancelled }}</span>
    </div>
    <ThinkingRow
      v-else-if="item.type === 'thinking'"
      :text="item.text"
      :streaming="streaming ?? false"
    />
    <CompactionDivider v-else-if="item.type === 'compaction'" :trigger="item.trigger" />
    <p
      v-else
      class="self-center text-center text-[12.5px] break-words whitespace-pre-wrap text-faint"
      data-test="notice"
      data-find
    >{{ item.text }}</p>
  </li>
</template>
