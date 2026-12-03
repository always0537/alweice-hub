<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { baseName, fileKey, parseKey } from '../files';
import { machineLabel } from '../i18n';
import { sessionTitle } from '../sessions';
import type { Item, Machine, Session } from '../types';
import { useFileTabs } from '../useFileTabs';
import Conversation from './Conversation.vue';
import FilePanel from './FilePanel.vue';
import FileView from './FileView.vue';
import Icon from './Icon.vue';
import StatusMark from './StatusMark.vue';

// The default slot fills the conversation area when no conversation is selected
const props = defineProps<{ session?: Session; items?: Item[]; itemsError?: string; machines: Machine[] }>();
const emit = defineEmits<{ openRail: [] }>();
const { t } = useI18n();

const files = useFileTabs();
const { state } = files;

// The agent may have changed files during its turn
const refreshTick = ref(0);
watch(
  () => [props.session?.id, props.session?.status] as const,
  ([id, now], [idBefore, before]) => id === idBefore && before === 'working' && now !== 'working' && refreshTick.value++,
);

const activeFile = computed(() => (state.active ? parseKey(state.active) : null));
const many = computed(() => props.machines.length > 1);
function machineName(id: string) {
  const m = props.machines.find((x) => x.id === id);
  return m ? machineLabel(m) : id;
}
const tabTip = (key: string) => {
  const { machineId, path } = parseKey(key);
  return many.value ? `${machineName(machineId)}: ${path}` : path;
};

const wide = () => matchMedia('(min-width: 1024px)').matches;
function opened() {
  if (!wide()) state.panelOpen = false;
}

const iconBtn = 'inline-grid size-7 shrink-0 place-items-center rounded-md text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg';
const tab =
  'group relative flex h-full max-w-[220px] min-w-0 shrink-0 items-center gap-1.5 border-r border-line pr-1 pl-3 text-[12.5px] transition-colors duration-100';
</script>

<template>
  <div class="flex min-h-0 min-w-0">
    <div class="relative flex min-h-0 min-w-0 flex-1 flex-col">
      <nav v-if="state.tabs.length" class="flex h-10 shrink-0 items-stretch border-b border-line bg-surface">
        <button type="button" :class="[iconBtn, 'mx-1 self-center md:hidden']" :aria-label="t('nav.openList')" @click="emit('openRail')">
          <Icon name="menu" />
        </button>
        <div class="flex min-w-0 flex-1 items-stretch overflow-x-auto [scrollbar-width:none]" role="tablist">
          <button
            v-if="session"
            type="button"
            role="tab"
            :aria-selected="state.active === null"
            :class="[tab, 'pr-3', state.active === null ? 'bg-bg text-fg' : 'text-muted hover:bg-surface-hover hover:text-fg']"
            :data-tip="t('files.conversation')"
            @click="files.activate(null)"
          >
            <span v-if="state.active === null" class="absolute inset-x-0 top-0 h-0.5 bg-accent" aria-hidden="true" />
            <StatusMark :status="session.status" />
            <span class="truncate font-medium">{{ sessionTitle(session) }}</span>
          </button>
          <div
            v-for="ft in state.tabs"
            :key="ft.key"
            role="tab"
            :aria-selected="state.active === ft.key"
            :class="[tab, state.active === ft.key ? 'bg-bg text-fg' : 'text-muted hover:bg-surface-hover hover:text-fg']"
            @auxclick.middle.prevent="files.close(ft.key)"
          >
            <span v-if="state.active === ft.key" class="absolute inset-x-0 top-0 h-0.5 bg-accent" aria-hidden="true" />
            <button
              type="button"
              class="flex min-w-0 items-center gap-1.5"
              :class="ft.pinned ? '' : 'italic'"
              :data-tip="ft.pinned ? tabTip(ft.key) : `${tabTip(ft.key)}\n${t('files.previewTab')}`"
              @click="files.activate(ft.key)"
              @dblclick="files.pin(ft.key)"
            >
              <Icon name="file" :size="13" class="text-faint" />
              <span class="truncate">{{ baseName(parseKey(ft.key).path) }}</span>
            </button>
            <button
              type="button"
              class="inline-grid size-5 shrink-0 place-items-center rounded-sm text-faint opacity-0 transition-opacity duration-100 group-hover:opacity-100 hover:bg-sunken hover:text-fg focus-visible:opacity-100"
              :class="state.active === ft.key ? 'opacity-100' : ''"
              :aria-label="t('files.closeTab', { name: baseName(parseKey(ft.key).path) })"
              @click="files.close(ft.key)"
            >
              <Icon name="close" :size="12" />
            </button>
          </div>
        </div>
        <button
          v-if="!state.panelOpen"
          type="button"
          :class="[iconBtn, 'mx-1.5 self-center']"
          :aria-label="t('files.show')"
          :data-tip="t('files.show')"
          @click="state.panelOpen = true"
        >
          <Icon name="files" />
        </button>
      </nav>

      <!-- key: switching conversations resets the composer and scroll position -->
      <Conversation
        v-if="session"
        v-show="state.active === null"
        :key="session.id"
        class="min-h-0 flex-1"
        :session="session"
        :items="items"
        :items-error="itemsError"
        :tabbed="state.tabs.length > 0"
        @open-rail="emit('openRail')"
        @open-files="state.panelOpen = true"
      />
      <div v-else v-show="state.active === null" class="relative flex min-h-0 flex-1 flex-col">
        <slot />
      </div>
      <FileView
        v-if="activeFile"
        :machine-id="activeFile.machineId"
        :machine="many ? machineName(activeFile.machineId) : undefined"
        :path="activeFile.path"
        :refresh-tick="refreshTick"
        @open-file="(p) => files.open(fileKey(activeFile!.machineId, p), true)"
      />

      <button
        v-if="!state.tabs.length && !state.panelOpen"
        type="button"
        class="absolute top-2.5 right-2.5 z-10 inline-grid size-8 place-items-center rounded-lg border border-line bg-surface text-muted shadow-sm hover:bg-surface-hover hover:text-fg max-md:hidden"
        :aria-label="t('files.show')"
        :data-tip="t('files.show')"
        @click="state.panelOpen = true"
      >
        <Icon name="files" />
      </button>
    </div>

    <template v-if="state.panelOpen">
      <div class="fixed inset-0 z-[25] bg-scrim lg:hidden" aria-hidden="true" @click="state.panelOpen = false" />
      <FilePanel
        class="w-[280px] shrink-0 max-lg:fixed max-lg:inset-y-0 max-lg:right-0 max-lg:z-30 max-lg:w-[min(320px,88vw)] max-lg:shadow-drawer"
        :machines="machines"
        :session="session"
        :refresh-tick="refreshTick"
        @opened="opened"
        @close="state.panelOpen = false"
      />
    </template>
  </div>
</template>
