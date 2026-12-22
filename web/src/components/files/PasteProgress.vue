<script setup lang="ts">
// The paste jobs still going on the panel's machine (PRD-38 C6b), at the bottom of the files
// panel: one line each, how far it got, and Cancel. Whichever window or device started them: the
// machine does the work, so they show here also after the page was closed and opened again.
import { computed, type Ref, shallowRef, watch } from 'vue'
import { ApiError, type MachineId, Unreachable } from '../../api'
import { cancelJob, type Job, jobs } from '../../files/jobs'
import { filesManage } from '../../files/manage'
import { notify } from '../../files/notice'
import { panelReady } from '../../files/panel'
import { panes } from '../../files/panes'
import { baseName } from '../../files/path'
import { followJobs } from '../../files/pasteResults'
import { texts } from '../../texts'

const machine = computed<MachineId | null>(() => {
  const m = panes.main.location?.machine ?? null
  if (m === null || !panelReady()) return null
  return filesManage(m) === 'ok' ? m : null
})

// The machine's shared list, taken outside the computed: the first take reads it from the core.
const source = shallowRef<{ machine: MachineId; jobs: Ref<Job[]> } | null>(null)
watch(
  machine,
  (m) => {
    source.value = m === null ? null : { machine: m, jobs: jobs(m) }
    if (m !== null) followJobs(m)
  },
  { immediate: true },
)
const going = computed(() =>
  (source.value?.jobs.value ?? []).filter((j) => j.state !== 'done' && j.state !== 'cancelled'),
)

function textOf(j: Job): string {
  // The item being worked on; before the work starts (checking, asking), as many as are done.
  const at = j.state === 'running' ? j.done + 1 : j.done
  const i = Math.min(at, j.total)
  const say = j.op === 'move' ? texts.movingProgress : texts.copyingProgress
  return say(i, j.total, texts.fileSize(j.bytes), texts.fileSize(j.totalBytes))
}

async function cancel(j: Job) {
  const m = source.value?.machine
  if (!m) return
  try {
    await cancelJob(m, j.id)
  } catch (e) {
    // A job that already ended or is gone says nothing: its list was read again, which shows
    // what became of it. Any other failure says why, as a failed answer to its conflicts does.
    if (e instanceof ApiError && e.code === 'JOB_NOT_FOUND') return
    if (!(e instanceof ApiError) && !(e instanceof Unreachable)) throw e
    const error =
      e instanceof ApiError
        ? { code: e.code, message: e.message }
        : { code: 'MACHINE_UNREACHABLE', message: texts.cantReachShort }
    notify({
      action: j.op === 'move' ? 'Moved' : 'Copied',
      items: [{ name: baseName(m, j.dest), error }],
    })
  }
}

const btn =
  'inline-flex h-6 shrink-0 items-center rounded-md border border-line px-2 text-[11.5px] font-medium text-fg hover:bg-sunken'
</script>

<template>
  <div
    v-if="going.length > 0"
    class="flex flex-col gap-1 border-t border-line px-3 py-2 text-[12.5px]"
    data-test="paste-progress"
  >
    <div v-for="j in going" :key="j.id" class="flex items-center gap-1.5" data-test="paste-job">
      <span class="min-w-0 flex-1 truncate" data-test="paste-text">{{ textOf(j) }}</span>
      <button type="button" :class="btn" data-test="paste-cancel" @click="void cancel(j)">
        {{ texts.cancel }}
      </button>
    </div>
  </div>
</template>
