<script setup lang="ts">
import { computed, ref } from 'vue'
import {
  ApiError,
  deleteSession,
  removeTeam,
  type MachineId,
  type Session,
  type TeamFailure,
} from '../../api'
import { removeSessions, titleOf, workersOf } from '../../sessions'
import { countWorkers, hasTeams, hasWorkers, sessionAt } from '../../teams'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'
import TeamFailures from '../ui/TeamFailures.vue'
import WorkersChoice from '../ui/WorkersChoice.vue'

const { session, machine = 'local' } = defineProps<{ session: Session; machine?: MachineId }>()
const emit = defineEmits<{ close: [] }>()

const title = computed(() => titleOf(session))
const question = computed(() =>
  (session.state === 'ended' ? texts.removeSessionConfirm : texts.removeLiveSessionConfirm)(
    title.value,
    session.agentName,
  ),
)

const lead = computed(() => sessionAt({ machine, id: session.id }) ?? session)
const hasTeam = computed(() => hasTeams() && hasWorkers(lead.value))
const removesTeam = ref(false)
const teamText = computed(() => {
  const { count, working } = countWorkers(lead.value)
  return texts.leadHasWorkers(title.value, count, working)
})

const busy = ref(false)
const error = ref('')
const failed = ref<TeamFailure[]>([])

async function removeAll(id: string): Promise<TeamFailure[]> {
  if (!hasTeam.value || !removesTeam.value) {
    await deleteSession(id, machine)
    return []
  }
  const workers = workersOf(id)
  const left = await removeTeam({ machine, id })
  if (left.length === 0) for (const w of workers) removeSessions([w.session.id], w.machine)
  return left
}

async function remove() {
  if (busy.value) return
  busy.value = true
  error.value = ''
  failed.value = []
  const id = session.id
  try {
    failed.value = await removeAll(id)
  } catch (e) {
    busy.value = false
    if (!(e instanceof ApiError)) return
    if (e.status !== 404) {
      error.value = e.message
      return
    }
  }
  busy.value = false
  if (failed.value.length > 0) return
  removeSessions([id], machine)
  emit('close')
}
</script>

<template>
  <Modal :title="texts.deleteConversation(title)" @close="emit('close')">
    <p class="text-[13.5px]" data-test="remove-session-text">{{ question }}</p>
    <WorkersChoice
      v-if="hasTeam"
      v-model="removesTeam"
      class="mt-3"
      :question="teamText"
      :keep="texts.removeOnlyLead"
      :keep-note="texts.workersStay"
      :remove="texts.removeWholeTeam"
      :disabled="busy"
    />
    <TeamFailures v-if="failed.length > 0" class="mt-3" :failed="failed" :say="texts.couldntRemove" />
    <p v-if="error" class="mt-3 text-[13px] text-error" role="alert" data-test="remove-session-error">
      {{ error }}
    </p>
    <template #footer>
      <Btn @click="emit('close')">{{ texts.cancel }}</Btn>
      <Btn variant="primary" :disabled="busy" data-test="confirm-remove-session" @click="remove">
        {{ texts.remove }}
      </Btn>
    </template>
  </Modal>
</template>
