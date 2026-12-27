<script setup lang="ts">
// Which agents a system prompt is copied to (PRD-65), and what that replaces in each. None is chosen to
// begin with: a copy leaves nothing of what they had.
import { computed, onMounted, reactive, useId, useTemplateRef, watch } from 'vue'
import type { PromptItem, Relation } from '../../prompts'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

export interface CopyTarget {
  item: PromptItem
  relation: Relation
  /** Why it cannot be written; said in place of `relation`. */
  whyNot: string | null
  /** What else there is to know before copying there. */
  notes: string[]
}

const { from, targets } = defineProps<{ from: PromptItem; targets: CopyTarget[] }>()
const emit = defineEmits<{ cancel: []; copy: [ids: string[]] }>()

/** One that says the same has nothing to get, but for what is typed in it and not saved. */
const canPick = ({ item, relation }: CopyTarget) =>
  relation !== 'unreadable' && (relation !== 'same' || item.dirty)
const pickable = computed(() => targets.filter(canPick))

const chosen = reactive(new Set<string>())
const picked = computed(() => pickable.value.filter(({ item }) => chosen.has(item.id)))
// The files are followed: one that cannot be picked any more is not picked again by itself later.
watch(pickable, (now) => {
  for (const id of [...chosen]) if (!now.some(({ item }) => item.id === id)) chosen.delete(id)
})

function pick(id: string, on: boolean) {
  if (on) chosen.add(id)
  else chosen.delete(id)
}
function pickAll(on: boolean) {
  for (const { item } of pickable.value) pick(item.id, on)
}
const isOn = (e: Event) => (e.target as HTMLInputElement).checked

const namesOf = (some: CopyTarget[]) => some.map(({ item }) => item.name)
const warnings = computed(() => {
  const replaced = namesOf(picked.value.filter(({ relation }) => relation === 'different'))
  const unsaved = namesOf(picked.value.filter(({ item }) => item.dirty))
  const said = []
  if (replaced.length > 0) said.push(texts.promptReplaces(replaced))
  if (unsaved.length > 0) said.push(texts.promptReplacesUnsaved(unsaved))
  return said
})

const id = useId()
const rootEl = useTemplateRef<HTMLElement>('root')
onMounted(() => {
  const first =
    rootEl.value!.querySelector<HTMLElement>('[data-test=prompt-copy-target] input:enabled') ??
    rootEl.value!.querySelector<HTMLElement>('[data-test=prompt-copy-cancel]')
  first?.focus({ preventScroll: true })
})

const row = 'flex min-h-9 items-center gap-2.5'
const box = 'size-[18px] shrink-0 accent-accent'
</script>

<template>
  <!-- 43px: up over the row of the heading too, which on a small phone is what makes it all fit. -->
  <div
    ref="root"
    role="group"
    :aria-labelledby="`${id}-title`"
    class="scroll-thin absolute right-0 bottom-0 z-10 flex max-h-[calc(100%+43px)] w-[min(350px,100%)] flex-col overflow-y-auto overscroll-contain rounded-[10px] border border-line-strong bg-surface py-3 text-[13.5px] shadow-md"
    data-test="prompt-copy-list"
  >
    <p :id="`${id}-title`" class="shrink-0 px-3.5 font-semibold break-words">{{ texts.copyPromptTo(from.name) }}</p>
    <!-- Gives way first when there is little room, then what is lost; the buttons never do. -->
    <div class="scroll-thin min-h-11 shrink-[1000000] overflow-y-auto overscroll-contain px-3.5">
      <label v-if="pickable.length > 1" class="cursor-pointer" :class="row">
        <input
          type="checkbox"
          :class="box"
          :checked="picked.length === pickable.length"
          data-test="prompt-copy-all"
          @change="pickAll(isOn($event))"
        />
        {{ texts.promptCopyAll }}
      </label>
      <div v-for="target in targets" :key="target.item.id" data-test="prompt-copy-target">
        <label :class="[row, canPick(target) ? 'cursor-pointer' : 'text-muted']">
          <input
            type="checkbox"
            :class="box"
            :checked="chosen.has(target.item.id)"
            :disabled="!canPick(target)"
            @change="pick(target.item.id, isOn($event))"
          />
          <span class="min-w-0 truncate" :title="target.item.name">{{ target.item.name }}</span>
          <span class="ml-auto flex shrink-0 gap-2 text-muted">
            <span v-if="target.item.dirty" class="text-waiting-ink">{{ texts.promptUnsaved }}</span>
            <span v-if="target.relation !== 'unreadable'">
              {{ texts.promptRelation[target.relation] }}
            </span>
          </span>
        </label>
        <p v-if="target.whyNot" class="pb-1 pl-7 text-xs break-words text-error">
          {{ target.whyNot }}
        </p>
        <p v-for="note in target.notes" :key="note" class="pb-1 pl-7 text-xs break-words text-muted">
          {{ note }}
        </p>
      </div>
    </div>
    <div
      v-if="warnings.length > 0"
      class="scroll-thin min-h-11 overflow-y-auto overscroll-contain px-3.5"
    >
      <p v-for="warning in warnings" :key="warning" class="mt-1 break-words text-muted">
        {{ warning }}
      </p>
    </div>
    <div class="mt-2 flex shrink-0 flex-wrap justify-end gap-2 px-3.5">
      <Btn data-test="prompt-copy-cancel" @click="emit('cancel')">{{ texts.cancel }}</Btn>
      <Btn
        variant="primary"
        :disabled="picked.length === 0"
        data-test="prompt-copy-go"
        @click="emit('copy', picked.map(({ item }) => item.id))"
      >
        {{ texts.copyPrompt(from.dirty, picked.length) }}
      </Btn>
    </div>
  </div>
</template>
