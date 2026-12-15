<script setup lang="ts">
// The question before an update as a modal, for the sidebar, which has no dialog to show it in;
// focus goes back to the button that asked once it closes (Modal.vue).
import { texts } from '../../texts'
import type { UpdatePlan } from '../../update'
import Modal from '../ui/Modal.vue'
import UpdateQuestion from './UpdateQuestion.vue'

const { plan } = defineProps<{ plan: UpdatePlan }>()
const emit = defineEmits<{ close: [] }>()
</script>

<template>
  <Modal :title="texts.updateConfirmTitle" @close="emit('close')">
    <UpdateQuestion :plan="plan" @cancel="emit('close')" @done="emit('close')" />
  </Modal>
</template>
