<script setup lang="ts">
// The groups of one machine's tree in the sidebar: the pinned section, then the projects (with
// their workspaces) or the status groups, each with its cards. Everything shown comes from the
// tree; collapsing and deleting go up to the sidebar.
import { computed } from 'vue'
import type { MachineId, Session } from '../../api'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import StatusMark from '../ui/StatusMark.vue'
import GroupRow from './GroupRow.vue'
import type { GroupBy, Project, StatusGroup, Tree } from './model'
import SessionCard from './SessionCard.vue'

const { tree, groupBy } = defineProps<{
  tree: Tree
  groupBy: GroupBy
  machine: MachineId
  /** The conversation selected, if it is of this machine; else `''`. */
  selectedId: string
  now: number
  /** The machine is offline or its Hub's version does not match: its cards are greyed. */
  dimmed: boolean
}>()
const emit = defineEmits<{ toggle: [key: string]; delete: [session: Session] }>()

const projects = computed(() => (groupBy === 'project' ? (tree.groups as Project[]) : []))
const statusGroups = computed(() => (groupBy === 'status' ? (tree.groups as StatusGroup[]) : []))

/** The tooltip of a project's row: its folder's, or the repo's main checkout. */
function projectTip(p: Project): string {
  if (p.single) return p.single.tip
  const first = p.workspaces[0]?.cards[0]?.session
  return first ? (first.folder.repo?.root ?? first.cwd) : ''
}

const list = 'ml-1.5 flex flex-col gap-1.5 border-l border-rail-line pt-0.5 pl-2.5'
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
    <ul v-if="!tree.pinned.collapsed" :class="list" data-test="card-list">
      <SessionCard
        v-for="c in tree.pinned.cards"
        :key="c.session.id"
        :session="c.session"
        :machine="machine"
        :status="c.status"
        :show-where="c.showWhere"
        :where="c.where"
        :selected="c.session.id === selectedId"
        :now="now"
        :dimmed="dimmed"
        @delete="emit('delete', c.session)"
      />
    </ul>
  </section>

  <section v-for="p in projects" :key="p.key" class="mt-1.5" data-test="project">
    <GroupRow
      kind="project"
      :label="p.title"
      :hint="p.hint"
      :tip="projectTip(p)"
      :workspace="p.single"
      :collapsed="p.collapsed"
      :count="p.count"
      :worst="p.worst"
      :machine="machine"
      :unusable="dimmed"
      @toggle="emit('toggle', p.key)"
    />
    <template v-if="!p.collapsed">
      <ul v-if="p.single" :class="list" data-test="card-list">
        <SessionCard
          v-for="c in p.single.cards"
          :key="c.session.id"
          :session="c.session"
          :machine="machine"
          :status="c.status"
          :show-where="c.showWhere"
          :where="c.where"
          :selected="c.session.id === selectedId"
          :now="now"
          :dimmed="dimmed"
          @delete="emit('delete', c.session)"
        />
      </ul>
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
          :unusable="dimmed"
          @toggle="emit('toggle', ws.key)"
        />
        <ul v-if="!ws.collapsed" :class="list" data-test="card-list">
          <SessionCard
            v-for="c in ws.cards"
            :key="c.session.id"
            :session="c.session"
            :machine="machine"
            :status="c.status"
            :show-where="c.showWhere"
            :where="c.where"
            :selected="c.session.id === selectedId"
            :now="now"
            :dimmed="dimmed"
            @delete="emit('delete', c.session)"
          />
        </ul>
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
      <!-- The row's name says the status already. -->
      <template #icon><StatusMark :status="g.status" aria-hidden="true" /></template>
    </GroupRow>
    <ul v-if="!g.collapsed" :class="list" data-test="card-list">
      <SessionCard
        v-for="c in g.cards"
        :key="c.session.id"
        :session="c.session"
        :machine="machine"
        :status="c.status"
        :show-where="c.showWhere"
        :where="c.where"
        :selected="c.session.id === selectedId"
        :now="now"
        :dimmed="dimmed"
        @delete="emit('delete', c.session)"
      />
    </ul>
  </section>
</template>
