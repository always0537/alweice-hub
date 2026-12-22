<script setup lang="ts">
// The page of a file's address: the current tab, once the address's code is known (App.vue shows
// Loading… until then). A new view for each file, so nothing of one shows in another, also when a
// file was renamed to the path of the one shown.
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
