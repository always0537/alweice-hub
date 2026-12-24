<script setup lang="ts">
// The plugins dialog (PRD-53): the marketplaces the Hub knows, and the plugins they offer to the
// agents.
import { texts } from '../../texts'
import Modal from '../ui/Modal.vue'
import PluginManager from './PluginManager.vue'

const emit = defineEmits<{ close: [] }>()
</script>

<template>
  <Modal :title="texts.plugins" wide @close="emit('close')">
    <PluginManager machine="local" :machine-name="texts.thisComputer" />
  </Modal>
</template>
