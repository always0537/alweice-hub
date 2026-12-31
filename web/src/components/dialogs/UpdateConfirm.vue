<script setup lang="ts">
import { texts } from '../../texts'
import type { UpdatePlan } from '../../update'
import { updateAndLead } from '../../updateLead'
import Modal from '../ui/Modal.vue'
import UpdateQuestion from './UpdateQuestion.vue'

const { plan } = defineProps<{ plan: UpdatePlan }>()
const emit = defineEmits<{ close: [] }>()
</script>

<template>
  <Modal :title="texts.updateConfirmTitle" @close="emit('close')">
    <UpdateQuestion :plan="plan" :start="updateAndLead" @cancel="emit('close')" @done="emit('close')" />
  </Modal>
</template>
