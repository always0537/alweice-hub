<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue'
import { ApiError, reasonOf } from '../../api'
import { type Diff, gitSupport, readDiff } from '../../git'
import { machineOf, machinesState } from '../../machines'
import { texts } from '../../texts'
import { usePolling } from '../../usePolling'
import { fullPathOf, type Tab } from '../../workspace/tabs'
import { codeText } from '../conversation/tools'
import DiffView from '../conversation/DiffView.vue'

const { tab } = defineProps<{ tab: Tab & { kind: 'diff' } }>()

const EVERY_MS = 3000

const path = computed(() => fullPathOf(tab))
const machineName = computed(() => machineOf(tab.machine)?.name ?? tab.machine)

const support = computed(() => gitSupport(tab.machine))
const found = computed(() => tab.machine === 'local' || machinesState.loaded)
const barred = computed(() => {
  if (!found.value || support.value === 'ok') return null
  if (support.value === 'offline') return texts.filesOffline(machineName.value)
  if (support.value === 'incompatible') return texts.machineIncompatibleComposer
  const version = machineOf(tab.machine)?.remoteVersion ?? texts.versionUnknown
  return texts.gitOutdated(machineName.value, version)
})

type Answer = { diff: Diff } | { problem: string }
const answer = shallowRef<Answer | null>(null)

function show(next: Answer): void {
  if (JSON.stringify(next) !== JSON.stringify(answer.value)) answer.value = next
}

function problemOf(e: ApiError): string {
  switch (e.code) {
    case 'FOLDER_NOT_FOLLOWED':
      return texts.folderNotFollowed
    case 'FOLDER_NOT_FOUND':
      return texts.folderNotFound
    case 'GIT_UNREADABLE':
      return texts.cantReadGitWhy(e.message)
    case 'MACHINE_OFFLINE':
    case 'MACHINE_UNREACHABLE':
      return texts.filesOffline(machineName.value)
    case 'MACHINE_INCOMPATIBLE':
      return texts.machineIncompatibleComposer
    default:
      return reasonOf(e)
  }
}

async function read(): Promise<void> {
  if (support.value !== 'ok') return
  const { root, group, path, from } = tab
  try {
    show({ diff: await readDiff(tab.machine, { root, group, path, from }) })
  } catch (e) {
    const isFromHub = e instanceof ApiError && e.status !== 0
    if (isFromHub) show({ problem: problemOf(e) })
  }
}

const readNow = usePolling(read, EVERY_MS)
watch(support, readNow)

const diff = computed(() =>
  barred.value === null && answer.value && 'diff' in answer.value ? answer.value.diff : null,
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
