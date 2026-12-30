<script setup lang="ts">
// The paste jobs still going on the machines of the file lists (PRD-38 C6b), at the bottom of the
// files panel: one line each, how far it got, and Cancel. Whichever window or device started them: the
// machine does the work, so they show here also after the page was closed and opened again.
import { computed, type Ref, shallowRef, watch } from 'vue'
import { ApiError, type MachineId, Unreachable } from '../../api'
import { cancelJob, type Job, jobs } from '../../files/jobs'
import { filesManage } from '../../files/manage'
import { notify } from '../../files/notice'
import { panelReady } from '../../files/panel'
import { paneMachines } from '../../files/panes'
import { baseName } from '../../files/path'
import { followJobs } from '../../files/pasteResults'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import { iconButton } from './iconButton'

const machines = computed(() =>
  panelReady() ? paneMachines().filter((m) => filesManage(m) === 'ok') : [],
)

// Each machine's shared list, taken outside the computed: the first take reads it from the core.
const sources = shallowRef<{ machine: MachineId; list: Ref<Job[]> }[]>([])
watch(
  () => machines.value.join('\u0000'),
  () => {
    sources.value = machines.value.map((machine) => ({ machine, list: jobs(machine) }))
    for (const m of machines.value) followJobs(m)
  },
  { immediate: true },
)
const going = computed(() =>
  sources.value.flatMap(({ machine, list }) =>
    list.value
      .filter((j) => j.state !== 'done' && j.state !== 'cancelled')
      .map((job) => ({ machine, job })),
  ),
)

function textOf(j: Job): string {
  // The item being worked on; before the work starts (checking, asking), as many as are done.
  const at = j.state === 'running' ? j.done + 1 : j.done
  const i = Math.min(at, j.total)
  const say = j.op === 'move' ? texts.movingProgress : texts.copyingProgress
  return say(i, j.total, texts.fileSize(j.bytes), texts.fileSize(j.totalBytes))
}

async function cancel(m: MachineId, j: Job) {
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
</script>

<template>
  <div
    v-if="going.length > 0"
    class="flex flex-col gap-1 border-t border-line px-3 py-2 text-[12.5px]"
    data-test="paste-progress"
  >
    <div
      v-for="{ machine, job } in going"
      :key="`${machine}\u0000${job.id}`"
      class="flex items-center gap-1.5"
      data-test="paste-job"
    >
      <span class="min-w-0 flex-1 truncate" data-test="paste-text">{{ textOf(job) }}</span>
      <button
        type="button"
        class="-my-0.5"
        :class="iconButton()"
        :aria-label="texts.cancel"
        :data-tip="texts.cancel"
        data-test="paste-cancel"
        @click="void cancel(machine, job)"
      >
        <Icon name="close" />
      </button>
    </div>
  </div>
</template>
