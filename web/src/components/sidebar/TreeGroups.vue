<script setup lang="ts">
import { computed } from 'vue'
import type { MachineId } from '../../api'
import { machineUnusable } from '../../machines'
import { texts } from '../../texts'
import type { ListedTab } from '../../workspace/tabs'
import Icon from '../ui/Icon.vue'
import StatusMark from '../ui/StatusMark.vue'
import CardList from './CardList.vue'
import GroupRow from './GroupRow.vue'
import type { Card, GroupBy, Project, StatusGroup, StillRunning, Tree } from './model'
import SchedulesFold from './SchedulesFold.vue'

const { tree, groupBy, machine } = defineProps<{
  tree: Tree
  groupBy: GroupBy
  machine: MachineId
  selected: ListedTab | null
  now: number
}>()
const emit = defineEmits<{
  toggle: [key: string]
  delete: [card: Card]
  stillRunning: [terminal: StillRunning]
}>()

const unusable = computed(() => machineUnusable(machine))
const projects = computed(() => (groupBy === 'project' ? (tree.groups as Project[]) : []))
const statusGroups = computed(() => (groupBy === 'status' ? (tree.groups as StatusGroup[]) : []))
</script>

<template>
  <section v-if="tree.pinned" class="mt-1.5" data-test="pinned">
    <GroupRow
      kind="pinned"
      :label="texts.pinned"
      :workspace="null"
      :collapsed="tree.pinned.collapsed"
      :count="tree.pinned.count"
      :worst="tree.pinned.worst"
      @toggle="emit('toggle', tree.pinned.key)"
    >
      <template #icon>
        <Icon name="pinFilled" :size="14" class="shrink-0 text-rail-faint" />
      </template>
    </GroupRow>
    <CardList
      v-if="!tree.pinned.collapsed"
      :cards="tree.pinned.cards"
      :terminals="tree.pinned.terminals"
      :machine="machine"
      :selected="selected"
      :now="now"
      @toggle="(key) => emit('toggle', key)"
      @delete="(card) => emit('delete', card)"
      @still-running="(terminal) => emit('stillRunning', terminal)"
    />
  </section>

  <section v-for="p in projects" :key="p.key" class="mt-1.5" data-test="project">
    <GroupRow
      kind="project"
      :label="p.title"
      :hint="p.hint"
      :tip="p.tip"
      :workspace="p.single"
      :collapsed="p.collapsed"
      :count="p.count"
      :worst="p.worst"
      :machine="machine"
      :unusable="unusable"
      @toggle="emit('toggle', p.key)"
    />
    <template v-if="!p.collapsed">
      <CardList
        v-if="p.single"
        :cards="p.single.cards"
        :terminals="p.single.terminals"
        :schedules="p.single.schedules"
        :machine="machine"
        :selected="selected"
        :now="now"
        @toggle="(key) => emit('toggle', key)"
        @delete="(card) => emit('delete', card)"
        @still-running="(terminal) => emit('stillRunning', terminal)"
      />
      <div
        v-for="ws in p.workspaces"
        :key="ws.key"
        class="ml-1.5 border-l border-rail-line pl-2"
        data-test="workspace"
      >
        <GroupRow
          kind="workspace"
          :label="ws.label"
          :tip="ws.tip"
          :workspace="ws"
          :collapsed="ws.collapsed"
          :count="ws.count"
          :worst="ws.worst"
          :machine="machine"
          :unusable="unusable"
          @toggle="emit('toggle', ws.key)"
        />
        <CardList
          v-if="!ws.collapsed"
          :cards="ws.cards"
          :terminals="ws.terminals"
          :schedules="ws.schedules"
          :machine="machine"
          :selected="selected"
          :now="now"
          @toggle="(key) => emit('toggle', key)"
          @delete="(card) => emit('delete', card)"
          @still-running="(terminal) => emit('stillRunning', terminal)"
        />
      </div>
    </template>
  </section>

  <section
    v-for="g in statusGroups"
    :key="g.key"
    class="mt-1.5"
    :data-status="g.status"
    data-test="status-group"
  >
    <GroupRow
      kind="status-group"
      :label="texts.statusGroup[g.status]"
      :workspace="null"
      :collapsed="g.collapsed"
      :count="g.count"
      :worst="null"
      @toggle="emit('toggle', g.key)"
    >
      <template #icon><StatusMark :status="g.status" aria-hidden="true" /></template>
    </GroupRow>
    <CardList
      v-if="!g.collapsed"
      :cards="g.cards"
      :terminals="[]"
      :machine="machine"
      :selected="selected"
      :now="now"
      @toggle="(key) => emit('toggle', key)"
      @delete="(card) => emit('delete', card)"
    />
  </section>

  <section v-if="tree.terminalGroup" class="mt-1.5" data-test="terminal-group">
    <GroupRow
      kind="terminal-group"
      :label="texts.terminals"
      :workspace="null"
      :collapsed="tree.terminalGroup.collapsed"
      :count="tree.terminalGroup.count"
      :worst="null"
      @toggle="emit('toggle', tree.terminalGroup.key)"
    >
      <template #icon>
        <Icon name="terminal" :size="14" class="shrink-0 text-rail-faint" />
      </template>
    </GroupRow>
    <CardList
      v-if="!tree.terminalGroup.collapsed"
      :cards="[]"
      :terminals="tree.terminalGroup.terminals"
      undivided
      :machine="machine"
      :selected="selected"
      :now="now"
      @still-running="(terminal) => emit('stillRunning', terminal)"
    />
  </section>

  <section v-if="tree.scheduleGroup" class="mt-1.5" data-test="schedule-group">
    <SchedulesFold
      :group="tree.scheduleGroup"
      :now="now"
      @toggle="emit('toggle', tree.scheduleGroup.key)"
    />
  </section>
</template>
