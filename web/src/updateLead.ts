import { computed, ref, watch } from 'vue'
import { type MachineId, startUpdate } from './api'
import { machinesState } from './machines'
import { isModalOpen } from './modals'
import { openMachines, ui } from './ui'
import { isUnderway, type UpdatePlan, updateOf, waitOf } from './update'

interface Asked {
  resultBefore: string
  hasRun: boolean
}

type Batch = Map<MachineId, Asked>

const batches = ref<Batch[]>([])

const shownResult = (id: MachineId) => JSON.stringify(updateOf(machinesState, id))

export async function updateAndLead(plan: UpdatePlan): ReturnType<typeof startUpdate> {
  const before = new Map(machinesState.order.map((id) => [id, shownResult(id)]))
  const started = await startUpdate(plan)
  const ids = [...(started.local ? ['local'] : []), ...started.machines]
  const asked = (id: MachineId): Asked => ({
    resultBefore: before.get(id) ?? shownResult(id),
    hasRun: false,
  })
  batches.value.push(new Map(ids.map((id) => [id, asked(id)])))
  forgetEnded()
  return started
}

function forgetEnded() {
  const isKnown = machinesState.local !== null
  if (!isKnown) return
  for (const batch of batches.value) {
    for (const [id, asked] of batch) {
      const update = updateOf(machinesState, id)
      if (isUnderway(update)) {
        asked.hasRun = true
        continue
      }
      const hasEnded = asked.hasRun || shownResult(id) !== asked.resultBefore
      if (!hasEnded) continue
      batch.delete(id)
      const othersGoOn = update?.status === 'done' || update?.status === 'up_to_date'
      if (id === 'local' && !othersGoOn) batch.clear()
    }
  }
  batches.value = batches.value.filter((batch) => batch.size > 0)
}

const waitingIn = (batch: Batch) =>
  [...batch.keys()].find((id) => waitOf(machinesState, id) !== null)

const waitingBatch = computed(() => batches.value.find((batch) => waitingIn(batch) !== undefined))

const seesMachines = computed(() => ui.dialog === 'settings' && ui.section === 'machines')

export function leadToWaits(): void {
  watch(() => [machinesState.local, machinesState.updates], forgetEnded, { flush: 'sync' })
  watch(
    [waitingBatch, seesMachines, isModalOpen],
    ([batch, isSeen, isBlocked]) => {
      if (batch === undefined || (isBlocked && !isSeen)) return
      if (!isSeen) openMachines({ machine: waitingIn(batch) })
      batches.value = batches.value.filter((b) => b !== batch)
    },
    { flush: 'post' },
  )
}
