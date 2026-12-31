<script setup lang="ts">
import { computed } from 'vue'
import { gitBarred, readDiff } from '../../git'
import { machinesState } from '../../machines'
import { texts } from '../../texts'
import { useGitReading } from '../../useGitReading'
import { fullPathOf, type Tab } from '../../workspace/tabs'
import { codeText } from '../conversation/tools'
import DiffView from '../conversation/DiffView.vue'

const { tab } = defineProps<{ tab: Tab & { kind: 'diff' } }>()

const path = computed(() => fullPathOf(tab))

const barred = computed(() => {
  const isFound = tab.machine === 'local' || machinesState.loaded
  return isFound ? gitBarred(tab.machine) : null
})

const answer = useGitReading(
  () => tab.machine,
  () => readDiff(tab.machine, tab),
)
const diff = computed(() =>
  barred.value === null && answer.value && 'found' in answer.value ? answer.value.found : null,
)
const rows = computed(
  () => diff.value?.rows.map(({ kind, text }) => ({ kind, line: text })) ?? [],
)
const status = computed(() => {
  const now = diff.value?.status ?? null
  if (now === null) return null
  const name = texts.diffStatus[now]
  return now === 'renamed' && tab.from !== null ? `${name} ${texts.renamedFrom(tab.from)}` : name
})
const message = computed(() => {
  if (barred.value !== null) return barred.value
  if (answer.value && 'problem' in answer.value) return answer.value.problem
  if (diff.value === null) return texts.loading
  const { shown } = diff.value
  if (shown === 'text') return null
  return shown === 'none' ? texts.noDiff[tab.group] : texts.diffNotShown[shown]
})
</script>

<template>
  <section class="flex min-h-0 flex-1 flex-col" data-test="diff-tab">
    <header
      class="flex shrink-0 flex-wrap items-baseline gap-x-3 border-b border-line px-4 py-1.5 text-[12.5px]"
    >
      <h2 class="min-w-0 font-mono break-all text-fg" data-test="diff-path">{{ path }}</h2>
      <span v-if="status" class="min-w-0 break-all text-muted" data-test="diff-status">{{ status }}</span>
    </header>
    <div
      tabindex="0"
      role="region"
      :aria-label="path"
      class="scroll-thin min-h-0 flex-1 overflow-auto focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none focus-visible:ring-inset"
      data-content-focus
      data-test="diff-body"
    >
      <p v-if="message" class="p-6 text-[13.5px] text-muted" data-test="diff-message">{{ message }}</p>
      <DiffView v-else :rows="rows" :frame="`${codeText} w-max min-w-full`" />
    </div>
  </section>
</template>
