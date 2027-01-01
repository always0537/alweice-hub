<script setup lang="ts">
import { computed } from 'vue'
import type { Item, ToolItem } from '../../api'
import { shownText } from '../../mail'
import { splitFiles } from '../../messageFiles'
import { texts } from '../../texts'
import Markdown from '../ui/Markdown.vue'
import Icon from '../ui/Icon.vue'
import CompactionDivider from './CompactionDivider.vue'
import { leadDecision } from './decision'
import { useHanded } from './handed'
import HandedCard from './HandedCard.vue'
import MailNote from './MailNote.vue'
import MailSource from './MailSource.vue'
import { showsMailText } from './mail'
import ThinkingRow from './ThinkingRow.vue'
import PictureCard from './PictureCard.vue'
import SentFiles from './SentFiles.vue'
import SentPictures from './SentPictures.vue'
import ToolCard from './ToolCard.vue'

const props = defineProps<{
  item: Item
  live: boolean
  streaming?: boolean
  index?: number
}>()

const own = computed(() => {
  const item = props.item
  if (item.type !== 'user') return { typed: '', paths: [] }
  return item.mail ? { typed: shownText(item), paths: [] } : splitFiles(item.text)
})

const notes = computed(() => (props.item.type === 'user' ? (props.item.notes ?? []) : []))

const showsText = computed(() => {
  const item = props.item
  if (item.type !== 'user') return false
  if (own.value.typed !== '') return true
  if (item.pictures?.length || own.value.paths.length) return false
  return !item.mail || showsMailText(item.mail, item.text)
})

const handed = useHanded(() => props.item)

const decision = computed(() =>
  props.item.type === 'request' ? leadDecision(props.item) : null,
)

const small = 'text-[12px] text-faint'
const wrapped = 'min-w-0 break-words whitespace-pre-wrap'

type Shown = ToolItem & { picture: { id: string; path: string; title: string | null } }
const picture = computed<Shown | null>(() => {
  const item = props.item
  if (item.type !== 'tool' || item.kind !== 'picture' || item.ok !== true) return null
  return typeof item.picture?.id === 'string' ? (item as Shown) : null
})
</script>

<template>
  <li :data-item="item.type" :data-index="index" data-test="item" class="flex min-w-0 flex-col">
    <MailNote v-for="(note, i) in notes" :key="i" :mail="note" searched />
    <div
      v-if="item.type === 'user'"
      class="my-1 flex max-w-[80%] flex-col gap-1 part-narrow:max-w-[92%]"
      :class="item.mail ? 'items-start self-start' : 'items-end self-end'"
      :data-test="item.mail ? 'mail' : undefined"
    >
      <MailSource v-if="item.mail" :mail="item.mail" searched />
      <SentPictures v-if="item.pictures?.length" :ids="item.pictures" />
      <SentFiles v-if="own.paths.length > 0" :paths="own.paths" searched />
      <!-- No whitespace around the text: pre-wrap would show it -->
      <p
        v-if="showsText"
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
    <HandedCard v-else-if="handed" :handed="handed" searched />
    <ToolCard v-else-if="item.type === 'tool'" :tool="item" :index="index" :live="live" />
    <p
      v-else-if="decision"
      class="flex min-h-[26px] min-w-0 items-center gap-2 text-[14px]"
      data-test="lead-decision"
    >
      <Icon name="shield" :size="15" class="text-faint" />
      <span class="min-w-0 truncate text-fg-2" :data-tip="decision.text" data-find>{{ decision.text }}</span>
      <span
        v-if="decision.about !== null"
        class="min-w-0 truncate text-faint"
        :data-tip="decision.about"
        data-test="lead-decision-about"
        data-find
        >{{ decision.about }}</span
      >
    </p>
    <div
      v-else-if="item.type === 'request'"
      class="flex min-w-0 flex-col gap-1 rounded-lg border border-line bg-surface px-3 py-2 text-[13.5px]"
      :data-kind="item.kind"
      data-test="answered-request"
    >
      <span :class="[wrapped, 'text-fg-2']" data-test="request-title" :data-find="item.label === null ? undefined : ''">{{ item.title }}</span>
      <span v-if="item.label !== null" :class="[wrapped, 'font-medium text-fg']" data-test="request-label" data-find>{{ item.label }}</span>
      <span v-else :class="[wrapped, small]" data-test="request-cancelled">{{ texts.cancelled }}</span>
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
