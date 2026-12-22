<script setup lang="ts">
// Asks about the name conflicts of the paste jobs of the panel's machine (PRD-38 I13): each job
// that is `asking` is asked about once in this window. Only while the panel shows: a job asking
// meanwhile waits, and is asked about once the panel opens. Another window may answer first; the
// question then goes away without calling the job off.
import { computed, onBeforeUnmount, type Ref, shallowRef, watch } from 'vue'
import { ApiError, type MachineId, Unreachable } from '../../api'
import { askConflicts } from '../../files/conflicts'
import { answerJob, cancelJob, type Job, jobs, refreshJobs } from '../../files/jobs'
import { filesManage } from '../../files/manage'
import { notify } from '../../files/notice'
import { panelReady } from '../../files/panel'
import { panes } from '../../files/panes'
import { baseName } from '../../files/path'
import { texts } from '../../texts'
import { rightPanelShown } from '../../workspace/layout'

const machine = computed<MachineId | null>(() => {
  const m = panes.main.location?.machine ?? null
  if (m === null || !rightPanelShown.value || !panelReady()) return null
  return filesManage(m) === 'ok' ? m : null
})

// The machine's shared list, taken outside the computed: the first take reads it from the core.
const source = shallowRef<{ jobs: Ref<Job[]> } | null>(null)
watch(machine, (m) => (source.value = m === null ? null : { jobs: jobs(m) }), { immediate: true })
const list = computed<Job[]>(() => source.value?.jobs.value ?? [])

/** The jobs asked about in this window, by machine and id. */
const asked = new Set<string>()
let asking: { key: string; stop: AbortController } | null = null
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
  asking = { key, stop }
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
  const m = machine.value
  const now = m === null ? [] : list.value.filter((j) => j.state === 'asking')
  if (asking && (m === null || !asking.key.startsWith(`${m}\u0000`))) {
    // Not shown any more: asked again once it is.
    asked.delete(asking.key)
    asking.stop.abort()
  } else if (asking && !now.some((j) => keyOf(m!, j.id) === asking!.key)) {
    asking.stop.abort()
  }
  if (asking || m === null) return
  const next = now.find((j) => !asked.has(keyOf(m, j.id)))
  if (next) void ask(m, next)
}

watch(
  () => [machine.value, list.value] as const,
  () => check(),
  { immediate: true },
)
onBeforeUnmount(() => {
  unmounted = true
  asking?.stop.abort()
})
</script>

<template>
  <span hidden />
</template>
