<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { api } from './api';
import AgentSettings from './components/AgentSettings.vue';
import Icon from './components/Icon.vue';
import NewSessionDialog from './components/NewSessionDialog.vue';
import Tooltip from './components/Tooltip.vue';
import Sidebar from './components/Sidebar.vue';
import Workspace from './components/Workspace.vue';
import { useSessions } from './sessions';
import { useSidebarLayout } from './useSidebarLayout';
import { useTheme } from './theme';
import type { AgentProfileView, Machine, NewSessionPreset, Session } from './types';

const theme = useTheme();
const { t } = useI18n();
const { sessions, items, itemErrors, connected, error: sessionsError, upsert, loadItems } = useSessions();
const selectedId = ref('');
const railOpen = ref(false);
const { width: railWidth, collapsed: railCollapsed } = useSidebarLayout();

const machines = ref<Machine[]>([]);
const usable = computed(() => machines.value.filter((m) => !m.ssh));
const profiles = ref<AgentProfileView[]>([]);
const profilesLoading = ref(true);
const loadError = ref('');
const dialog = ref<'none' | 'settings' | 'newSession'>('none');
const newSessionPreset = ref<NewSessionPreset>();

onMounted(async () => {
  try {
    [machines.value, profiles.value] = await Promise.all([api.machines(), api.allProfiles()]);
  } catch (e) {
    loadError.value = (e as Error).message;
  } finally {
    profilesLoading.value = false;
  }
});

const session = computed(() => sessions.value.find((s) => s.id === selectedId.value));
const sessionItems = computed(() => (session.value ? items.value[session.value.id] : undefined));

watch(
  () => sessions.value.map((s) => s.id).join(),
  () => {
    if (!sessions.value.some((s) => s.id === selectedId.value)) selectedId.value = sessions.value[0]?.id ?? '';
  },
);
watch(selectedId, (id) => id && loadItems(id), { immediate: true });

const banner = computed(() => loadError.value || sessionsError.value || (connected.value ? '' : t('error.disconnected')));

function select(id: string) {
  selectedId.value = id;
  railOpen.value = false;
}

function openDialog(which: 'settings' | 'newSession', preset?: NewSessionPreset) {
  dialog.value = which;
  newSessionPreset.value = preset;
  railOpen.value = false;
}

function created(s: Session) {
  upsert(s);
  selectedId.value = s.id;
  dialog.value = 'none';
}

async function rename(id: string, name: string | null) {
  try {
    upsert(await api.update(id, { name }));
  } catch (e) {
    loadError.value = (e as Error).message;
  }
}

async function remove(id: string) {
  try {
    await api.removeSession(id);
  } catch (e) {
    loadError.value = (e as Error).message;
  }
}
</script>

<template>
  <div
    class="grid h-dvh grid-cols-[minmax(0,1fr)] bg-bg md:grid-cols-(--rail-cols)"
    :style="{ '--rail-cols': railCollapsed ? 'minmax(0,1fr)' : `${railWidth}px minmax(0,1fr)` }"
  >
    <Sidebar
      v-model:theme="theme"
      v-model:width="railWidth"
      :machines="usable"
      :sessions="sessions"
      :selected-id="session?.id ?? ''"
      :agent-count="profiles.length"
      class="max-md:fixed max-md:inset-y-0 max-md:left-0 max-md:z-30 max-md:w-[min(300px,86vw)] max-md:transition-transform max-md:duration-200 motion-reduce:transition-none"
      :class="[railOpen ? '' : 'max-md:-translate-x-full', railCollapsed ? 'md:hidden' : '']"
      @collapse="railCollapsed = true"
      @select="select"
      @remove="remove"
      @rename="rename"
      @new-session="(preset) => openDialog('newSession', preset)"
      @open-settings="openDialog('settings')"
    />
    <div v-if="railOpen" class="fixed inset-0 z-[25] bg-scrim md:hidden" aria-hidden="true" @click="railOpen = false" />
    <button
      v-if="railCollapsed"
      type="button"
      class="fixed top-2.5 left-2.5 z-20 inline-grid size-8 place-items-center rounded-lg border border-line bg-surface text-muted shadow-sm hover:bg-surface-hover hover:text-fg max-md:hidden"
      :aria-label="t('sidebar.expand')"
      :data-tip="t('sidebar.expand')"
      @click="railCollapsed = false"
    >
      <Icon name="sidebar" />
    </button>

    <Workspace
      :session="session"
      :items="sessionItems"
      :items-error="session ? itemErrors[session.id] : undefined"
      :machines="usable"
      @open-rail="railOpen = true"
    >
      <main class="flex flex-1 flex-col items-center justify-center p-6 text-center">
        <button
          type="button"
          class="absolute top-3 left-3 inline-grid size-[30px] place-items-center rounded-lg text-muted hover:bg-sunken hover:text-fg md:hidden"
          :aria-label="t('nav.openList')"
          @click="railOpen = true"
        >
          <Icon name="menu" />
        </button>
        <p class="mb-1.5 text-base font-semibold">{{ t('app.emptyTitle') }}</p>
        <p class="mb-4 text-[13.5px] text-muted">{{ t('app.emptyHint') }}</p>
        <button
          type="button"
          class="inline-flex h-8 items-center gap-1.5 rounded-lg border border-accent bg-accent px-3 text-[13.5px] font-medium text-accent-ink hover:bg-accent-hover"
          @click="openDialog('newSession', usable.length === 1 ? { machineId: usable[0].id } : undefined)"
        >
          <Icon name="plus" />
          {{ t('newSession.title') }}
        </button>
      </main>
    </Workspace>

    <AgentSettings v-if="dialog === 'settings'" v-model:profiles="profiles" v-model:machines="machines" @close="dialog = 'none'" />
    <NewSessionDialog
      v-if="dialog === 'newSession'"
      :profiles="profiles"
      :machines="usable"
      :loading="profilesLoading"
      :preset="newSessionPreset"
      @close="dialog = 'none'"
      @created="created"
      @open-settings="dialog = 'settings'"
    />

    <p
      v-if="banner"
      class="fixed right-4 bottom-4 z-40 max-w-sm rounded-lg border border-error-border bg-error-tint px-3.5 py-2.5 text-[13px] text-error shadow-md"
      role="alert"
    >
      {{ banner }}
    </p>
    <Tooltip />
  </div>
</template>
