<script setup lang="ts">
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
  const at = j.state === 'running' ? j.done + 1 : j.done
  const i = Math.min(at, j.total)
  const say = j.op === 'move' ? texts.movingProgress : texts.copyingProgress
  return say(i, j.total, texts.fileSize(j.bytes), texts.fileSize(j.totalBytes))
}

async function cancel(m: MachineId, j: Job) {
  try {
    await cancelJob(m, j.id)
  } catch (e) {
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
