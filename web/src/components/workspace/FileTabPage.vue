<script setup lang="ts">
// The current tab when it is a file, whether or not the address has its code yet. A new view for
// each file, so nothing of one shows in another, also when a file was renamed to the path of the
// one shown.
import FileTab from '../files/FileTab.vue'
import { activeTab, replacedTabs, tabKey } from '../../workspace/tabs'
</script>

<template>
  <FileTab
    v-if="activeTab?.kind === 'file'"
    :key="`${replacedTabs} ${tabKey(activeTab)}`"
    :machine="activeTab.machine"
    :path="activeTab.path"
    :line="activeTab.line"
  />
</template>
