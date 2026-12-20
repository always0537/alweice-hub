<script setup lang="ts">
// The bottom of the files panel (PRD-38): the parts added with `addPanelFooter`, then the result
// notice. Beside the tree, not in it: one coming or going makes the tree shorter or taller and
// leaves its scroll position as it is.
import { panelFooter } from '../../files/footer'
import FileNotice from './FileNotice.vue'
</script>

<template>
  <div class="flex shrink-0 flex-col" data-test="panel-footer">
    <component :is="part.component" v-for="part in panelFooter" :key="part.id" />
    <FileNotice />
  </div>
</template>
