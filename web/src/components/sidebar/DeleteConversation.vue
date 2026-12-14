<script setup lang="ts">
// Asks before taking a conversation off Hub's list (ending it first when it runs). A conversation
// that is already gone (404) counts as removed; any other refusal shows the core's message and
// leaves the list alone.
import { computed, ref } from 'vue'
import { ApiError, deleteSession, type MachineId, type Session } from '../../api'
import { removeSessions, titleOf } from '../../sessions'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

const { session, machine = 'local' } = defineProps<{ session: Session; machine?: MachineId }>()
const emit = defineEmits<{ close: [] }>()

const title = computed(() => titleOf(session))
const question = computed(() =>
  (session.state === 'ended' ? texts.removeSessionConfirm : texts.removeLiveSessionConfirm)(
    title.value,
    session.agentName,
  ),
)

const busy = ref(false)
const error = ref('')

async function remove() {
  if (busy.value) return
  busy.value = true
  error.value = ''
  const id = session.id
  try {
    await deleteSession(id, machine)
  } catch (e) {
    busy.value = false
    // Unreachable and signed out are shown by the app.
    if (!(e instanceof ApiError)) return
    if (e.status !== 404) {
      error.value = e.message
      return
    }
    // Already gone: nothing left to remove.
  }
  busy.value = false
  removeSessions([id], machine)
  emit('close')
}
</script>

<template>
  <Modal :title="texts.deleteConversation(title)" @close="emit('close')">
    <p class="text-[13.5px]" data-test="remove-session-text">{{ question }}</p>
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
