<script setup lang="ts">
import { computed } from 'vue'
import { type FooterScope, panelFooter } from '../../files/footer'
import FileNotice from './FileNotice.vue'

const { scope } = defineProps<{ scope: FooterScope }>()
const parts = computed(() => panelFooter.filter((p) => p.scope === scope))
</script>

<template>
  <div
    class="flex shrink-0 flex-col"
    :data-test="scope === 'area' ? 'panel-footer' : 'pane-footer'"
  >
    <component :is="part.component" v-for="part in parts" :key="part.id" />
    <FileNotice v-if="scope === 'area'" />
  </div>
</template>
