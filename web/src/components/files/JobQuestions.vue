<script setup lang="ts">
// Asks about the name conflicts of the paste jobs of the file lists' machines (PRD-38 I13): each job
// that is `asking` is asked about once in this window, one job at a time whichever machine it is
// on. Only while the panel shows: a job asking
// meanwhile waits, and is asked about once the panel opens. Another window may answer first; the
// question then goes away without calling the job off.
import { computed, onBeforeUnmount, type Ref, shallowRef, watch } from 'vue'
import { ApiError, type MachineId, Unreachable } from '../../api'
import { askConflicts } from '../../files/conflicts'
import { answerJob, cancelJob, type Job, jobs, refreshJobs } from '../../files/jobs'
import { filesManage } from '../../files/manage'
import { notify } from '../../files/notice'
import { panelReady } from '../../files/panel'
import { paneMachines } from '../../files/panes'
import { baseName } from '../../files/path'
import { texts } from '../../texts'
import { rightPanelShown } from '../../workspace/layout'

const machines = computed(() =>
  rightPanelShown.value && panelReady()
    ? paneMachines().filter((m) => filesManage(m) === 'ok')
    : [],
)

// Each machine's shared list, taken outside the computed: the first take reads it from the core.
const sources = shallowRef<{ machine: MachineId; list: Ref<Job[]> }[]>([])
watch(
  () => machines.value.join('\u0000'),
  () => {
    sources.value = machines.value.map((machine) => ({ machine, list: jobs(machine) }))
  },
  { immediate: true },
)
/** The jobs that wait for answers. */
const waiting = computed(() =>
  sources.value.flatMap(({ machine, list }) =>
    list.value.filter((j) => j.state === 'asking').map((job) => ({ machine, job })),
  ),
)

/** The jobs asked about in this window, by machine and id. */
const asked = new Set<string>()
let asking: { machine: MachineId; key: string; stop: AbortController } | null = null
let unmounted = false

const keyOf = (m: MachineId, id: string) => `${m}\u0000${id}`
const lastName = (rel: string) =>
  rel
    .split(/[\\/]/)
    .filter((n) => n !== '')
    .at(-1) ?? rel

async function ask(m: MachineId, job: Job) {
  const key = keyOf(m, job.id)
  const stop = new AbortController()
  asked.add(key)
  asking = { machine: m, key, stop }
  const answers = await askConflicts(
    job.conflicts.map((c) => ({
      key: c.rel,
      name: lastName(c.rel),
      existing: c.existing,
      incoming: c.incoming,
    })),
    { signal: stop.signal },
  )
  if (asking?.key === key) asking = null
  if (stop.signal.aborted) {
    check()
    return
  }
  try {
    if (answers === null) await cancelJob(m, job.id)
    else await answerJob(m, job.id, answers)
  } catch (e) {
    // A job that stopped asking or is gone says nothing: its list was read again, which shows
    // what became of it.
    const behind =
      e instanceof ApiError && (e.code === 'JOB_NOT_FOUND' || e.code === 'JOB_NOT_ASKING')
    if (!behind && (e instanceof ApiError || e instanceof Unreachable)) {
      const error =
        e instanceof ApiError
          ? { code: e.code, message: e.message }
          : { code: 'MACHINE_UNREACHABLE', message: texts.cantReachShort }
      notify({
        action: job.op === 'move' ? 'Moved' : 'Copied',
        items: [{ name: baseName(m, job.dest), error }],
      })
      // Asked again once its list, read anew, says it still waits for answers.
      await refreshJobs(m)
      asked.delete(key)
    }
  }
  check()
}

function check() {
  if (unmounted) return
  if (asking) {
    const { machine, key, stop } = asking
    if (!sources.value.some((s) => s.machine === machine)) {
      // Not shown any more: asked again once it is.
      asked.delete(key)
      stop.abort()
    } else if (!waiting.value.some((w) => keyOf(w.machine, w.job.id) === key)) stop.abort()
    return
  }
  const next = waiting.value.find((w) => !asked.has(keyOf(w.machine, w.job.id)))
  if (next) void ask(next.machine, next.job)
}

watch([sources, waiting], () => check(), { immediate: true })
onBeforeUnmount(() => {
  unmounted = true
  asking?.stop.abort()
})
</script>

<template>
  <span hidden />
</template>
