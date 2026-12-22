<script setup lang="ts">
// The bottom of a file list (`pane`) or of the whole files panel (`area`) (PRD-38): the parts added
// for it with `addPanelFooter`, then, for the panel, the result notice. Beside the tree, not in it:
// one coming or going makes the tree shorter or taller and leaves its scroll position as it is.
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
