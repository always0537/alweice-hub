<script setup lang="ts">
import { computed } from 'vue'
import type { MachineId } from '../../api'
import { baseName, joinPath } from '../../files/path'
import type { ChangedFile, ListedFiles } from '../../git'
import { texts } from '../../texts'
import { activeTab, type DiffGroup, openDiff, tabKey } from '../../workspace/tabs'
import GroupIcon from '../workspace/GroupIcon.vue'
import StatusIcon from './StatusIcon.vue'

const { group, listed, machine, root } = defineProps<{
  group: DiffGroup
  listed: ListedFiles
  machine: MachineId
  root: string
}>()

const count = computed(() => {
  const { files, more } = listed
  return more === null ? `${files.length}+` : `${files.length + more}`
})
const moreText = computed(() => {
  if (listed.more === null) return texts.moreFilesNotListed
  return listed.more > 0 ? texts.moreFiles(listed.more) : null
})

const fullPath = (file: ChangedFile) => joinPath(machine, root, file.path)
const withOldPath = (text: string, { from }: ChangedFile) =>
  from === null ? text : `${text} ${texts.renamedFrom(from)}`

function nameOf(file: ChangedFile): string {
  const { status, added, removed } = file
  const hasLines = added !== null && removed !== null
  return texts.nameWithDetails(withOldPath(texts.diffStatus[status], file), [
    fullPath(file),
    ...(hasLines ? [texts.diffStat(added, removed)] : []),
  ])
}

function isOpen({ path, from }: ChangedFile): boolean {
  const tab = activeTab.value
  return tab !== null && tabKey(tab) === tabKey({ kind: 'diff', machine, root, path, from, group })
}
</script>

<template>
  <section :aria-label="texts.diffGroup[group]" data-test="git-group" :data-group="group">
    <h3
      class="flex w-fit items-center gap-1.5 px-3 pt-3 pb-1 text-xs font-medium text-muted"
      :data-tip="texts.diffGroup[group]"
      data-test="git-group-title"
    >
      <GroupIcon :group="group" />
      <span>{{ count }}</span>
    </h3>
    <ul class="m-0 list-none p-0">
      <li v-for="file in listed.files" :key="file.path">
        <button
          type="button"
          class="flex min-h-7 w-full min-w-0 items-center gap-2 px-3 text-left text-[13px] focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none focus-visible:ring-inset max-md:min-h-9"
          :class="isOpen(file) ? 'bg-accent-tint text-fg' : 'text-fg-2 hover:bg-sunken hover:text-fg'"
          :aria-label="nameOf(file)"
          :aria-current="isOpen(file) || undefined"
          :data-tip="withOldPath(fullPath(file), file)"
          :data-path="file.path"
          data-test="git-file"
          @click="openDiff(machine, root, file, group)"
        >
          <StatusIcon :status="file.status" />
          <span class="min-w-0 flex-1 truncate" data-test="git-file-name">{{
            baseName(machine, file.path)
          }}</span>
          <span
            v-if="file.added || file.removed"
            class="flex shrink-0 items-center gap-1.5 font-mono text-xs"
            data-test="git-file-stat"
          >
            <span v-if="file.added" class="text-add-ink">+{{ file.added }}</span>
            <span v-if="file.removed" class="text-del-ink">−{{ file.removed }}</span>
          </span>
        </button>
      </li>
    </ul>
    <p v-if="moreText" class="px-3 py-1 text-xs text-muted" data-test="git-more">{{ moreText }}</p>
  </section>
</template>
