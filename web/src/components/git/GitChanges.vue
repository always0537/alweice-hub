<script setup lang="ts">
import { computed, ref } from 'vue'
import type { MachineId } from '../../api'
import { readChanges } from '../../git'
import { texts } from '../../texts'
import { useGitReading } from '../../useGitReading'
import { iconButton } from '../files/iconButton'
import Icon from '../ui/Icon.vue'
import GitGroup from './GitGroup.vue'

const { machine, folder } = defineProps<{ machine: MachineId; folder: string }>()

const answer = useGitReading(
  () => machine,
  () => readChanges(machine, folder),
)
const changes = computed(() =>
  answer.value !== null && 'found' in answer.value ? answer.value.found : null,
)
const branch = computed(() => {
  if (changes.value === null) return ''
  const { branch, head } = changes.value
  if (branch !== null) return branch
  return head === null ? texts.notOnAnyBranch : texts.detachedAt(head)
})
const groups = computed(() => {
  if (changes.value === null) return []
  const { uncommitted, committed } = changes.value
  return [
    { name: 'uncommitted' as const, listed: uncommitted },
    { name: 'committed' as const, listed: committed ?? { files: [], more: 0 } },
  ].filter(({ listed }) => listed.files.length > 0 || listed.more !== 0)
})
const message = computed(() => {
  if (answer.value === null) return texts.loading
  if ('problem' in answer.value) return answer.value.problem
  return groups.value.length === 0 ? texts.noChanges : null
})
const remoteProblem = computed(() => {
  const why = changes.value?.fetchProblem ?? null
  return why === null ? null : texts.remoteNotChecked(why)
})
const isProblemOpen = ref(false)
</script>

<template>
  <header v-if="changes" class="shrink-0 border-b border-line px-3 py-1.5 text-[12.5px]">
    <div class="flex min-h-7 min-w-0 items-center gap-2">
      <span class="grid shrink-0 text-muted" :data-tip="texts.branch" data-test="git-branch-icon">
        <Icon name="branch" :size="14" />
        <span class="sr-only">{{ texts.branch }}</span>
      </span>
      <span class="min-w-0 flex-1 truncate text-fg" :data-tip="branch" data-test="git-branch">{{
        branch
      }}</span>
      <span
        v-if="changes.ahead"
        class="flex shrink-0 items-center gap-0.5 font-mono text-xs text-fg-2"
        :data-tip="texts.toPush"
        data-test="git-ahead"
      >
        <Icon name="arrowUp" :size="12" />
        <span class="sr-only">{{ texts.toPush }}</span>
        {{ changes.ahead }}
      </span>
      <span
        v-if="changes.behind"
        class="flex shrink-0 items-center gap-0.5 font-mono text-xs text-fg-2"
        :data-tip="texts.toPull"
        data-test="git-behind"
      >
        <Icon name="arrowDown" :size="12" />
        <span class="sr-only">{{ texts.toPull }}</span>
        {{ changes.behind }}
      </span>
      <button
        v-if="remoteProblem"
        type="button"
        class="-mr-1.5"
        :class="iconButton()"
        :aria-label="remoteProblem"
        :data-tip="remoteProblem"
        :aria-expanded="isProblemOpen"
        data-test="git-remote-problem"
        @click="isProblemOpen = !isProblemOpen"
      >
        <Icon name="alert" :size="14" class="text-waiting" />
      </button>
    </div>
    <p
      v-if="remoteProblem && isProblemOpen"
      class="pb-1 text-[12px] break-words text-muted"
      data-test="git-remote-problem-text"
    >
      {{ remoteProblem }}
    </p>
  </header>
  <p v-if="message" class="p-3 text-[13px] break-words text-muted" role="status" data-test="git-message">
    {{ message }}
  </p>
  <div
    v-else-if="changes"
    class="scroll-thin min-h-0 flex-1 overflow-x-hidden overflow-y-auto pb-3"
    data-test="git-files"
  >
    <GitGroup
      v-for="{ name, listed } in groups"
      :key="name"
      :group="name"
      :listed="listed"
      :machine="machine"
      :root="changes.root"
    />
  </div>
</template>
