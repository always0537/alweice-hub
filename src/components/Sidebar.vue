<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { locales, machineLabel } from '../i18n';
import { clampWidth, SIDEBAR_WIDTH } from '../useSidebarLayout';
import { ago, sessionTitle } from '../sessions';
import type { Theme } from '../theme';
import type { Machine, NewSessionPreset, Session } from '../types';
import AgentLogo from './AgentLogo.vue';
import Btn from './Btn.vue';
import Icon from './Icon.vue';
import StatusMark from './StatusMark.vue';

const props = defineProps<{ machines: Machine[]; sessions: Session[]; selectedId: string; agentCount: number }>();
const theme = defineModel<Theme>('theme', { required: true });
const width = defineModel<number>('width', { required: true });
const emit = defineEmits<{
  select: [id: string];
  remove: [id: string];
  newSession: [preset?: NewSessionPreset];
  openSettings: [];
  collapse: [];
  rename: [id: string, name: string | null];
}>();
const { t, locale } = useI18n();

type Filter = 'all' | 'waiting' | 'working';
const filter = ref<Filter>('all');
const query = ref('');
const collapsed = ref<Record<string, boolean>>({});
const now = ref(Date.now());
const tick = setInterval(() => (now.value = Date.now()), 30000);
onBeforeUnmount(() => clearInterval(tick));

const title = sessionTitle;
const waitingSessions = computed(() => props.sessions.filter((s) => s.status === 'waiting'));
const workingCount = computed(() => props.sessions.filter((s) => s.status === 'working').length);
const machineById = computed(() => new Map(props.machines.map((m) => [m.id, m])));
const normalizedQuery = computed(() => query.value.trim().toLowerCase());
const hasActiveFilter = computed(() => filter.value !== 'all' || normalizedQuery.value.length > 0);

const visibleSessions = computed(() =>
  props.sessions.filter((s) => {
    if (filter.value !== 'all' && s.status !== filter.value) return false;
    const q = normalizedQuery.value;
    if (!q) return true;
    const m = machineById.value.get(s.machineId);
    return [title(s), s.cwd, s.agentName, m ? machineLabel(m) : ''].some((x) => x.toLowerCase().includes(q));
  }),
);

const folderKey = (machineId: string, cwd: string) => `${machineId}
${cwd}`;
const basename = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

/** Machine → working folder → conversations, by creation time so busy ones don't jump around */
const groups = computed(() =>
  props.machines
    .map((m) => {
      const mine = visibleSessions.value.filter((s) => s.machineId === m.id).sort((a, b) => b.createdAt - a.createdAt);
      const folders = new Map<string, Session[]>();
      for (const s of mine) {
        const key = s.mainCwd ?? s.cwd;
        folders.set(key, [...(folders.get(key) ?? []), s]);
      }
      return { machine: m, count: mine.length, folders: [...folders].map(([cwd, list]) => ({ cwd, name: basename(cwd), list })) };
    })
    .filter((g) => !hasActiveFilter.value || g.count > 0),
);

const navRows = computed(() => [
  { key: 'waiting' as const, label: t('status.waiting'), count: waitingSessions.value.length },
  { key: 'working' as const, label: t('status.working'), count: workingCount.value },
]);

function navClass(key: Filter, count: number) {
  if (filter.value === key) return key === 'waiting' ? 'bg-waiting-tint text-waiting-ink' : 'bg-rail-active text-rail-fg';
  if (key === 'waiting' && count > 0) return 'text-waiting hover:bg-rail-raise';
  return 'text-rail-muted hover:bg-rail-raise hover:text-rail-fg';
}

function jumpNextWaiting() {
  const list = waitingSessions.value;
  if (list.length === 0) return;
  const i = list.findIndex((s) => s.id === props.selectedId);
  emit('select', list[(i + 1) % list.length].id);
}

function cardClass(s: Session) {
  if (s.id === props.selectedId) return 'border-accent bg-accent-tint shadow-[inset_3px_0_0_var(--accent)]';
  if (s.status === 'waiting') return 'border-waiting-border bg-rail-raise hover:border-waiting';
  return 'border-rail-line hover:border-line-strong hover:bg-rail-raise';
}

function titleClass(s: Session) {
  if (s.id === props.selectedId) return 'font-medium text-rail-fg';
  if (s.status === 'waiting') return 'font-medium text-rail-waiting-fg';
  if (s.status === 'ended') return 'text-rail-faint';
  return 'text-rail-fg';
}

const renamingId = ref<string | null>(null);
const draft = ref('');

async function startRename(s: Session) {
  renamingId.value = s.id;
  draft.value = s.name ?? '';
  await nextTick();
  const input = document.getElementById(`rename-${s.id}`) as HTMLInputElement | null;
  input?.focus();
  input?.select();
}

function commitRename(s: Session) {
  if (renamingId.value !== s.id) return;
  renamingId.value = null;
  const name = draft.value.trim();
  if (name !== (s.name ?? '')) emit('rename', s.id, name || null);
}

const resizing = ref(false);

function startResize(e: PointerEvent) {
  if (e.button !== 0) return;
  e.preventDefault();
  const handle = e.currentTarget as HTMLElement;
  const startX = e.clientX;
  const startWidth = width.value;
  handle.setPointerCapture(e.pointerId);
  resizing.value = true;
  document.body.classList.add('cursor-col-resize', 'select-none');
  const move = (ev: PointerEvent) => (width.value = clampWidth(startWidth + ev.clientX - startX));
  const end = () => {
    resizing.value = false;
    document.body.classList.remove('cursor-col-resize', 'select-none');
    handle.removeEventListener('pointermove', move);
    handle.removeEventListener('pointerup', end);
    handle.removeEventListener('pointercancel', end);
  };
  handle.addEventListener('pointermove', move);
  handle.addEventListener('pointerup', end);
  handle.addEventListener('pointercancel', end);
}

function onResizeKey(e: KeyboardEvent) {
  const next = { ArrowLeft: width.value - 16, ArrowRight: width.value + 16, Home: SIDEBAR_WIDTH.min, End: SIDEBAR_WIDTH.max }[e.key];
  if (next === undefined) return;
  e.preventDefault();
  width.value = clampWidth(next);
}

const nextLocale = computed(() => locales.find((l) => l.key !== locale.value)!);
const cardAction = 'grid size-6 place-items-center rounded-md text-rail-muted hover:bg-rail-active hover:text-rail-fg';
const footBtn = 'inline-grid size-8 place-items-center rounded-md text-rail-muted transition-colors duration-100 hover:bg-rail-raise hover:text-rail-fg';
</script>

<template>
  <nav class="relative flex min-h-0 flex-col border-r border-rail-line bg-rail text-rail-fg" :aria-label="t('sidebar.label')">
    <div class="flex h-12 shrink-0 items-center gap-2 px-4">
      <Icon name="brand" class="text-accent" />
      <span class="min-w-0 flex-1 truncate text-[14px] font-semibold">Alweice Agent Hub</span>
      <button
        type="button"
        class="-mr-1.5 grid size-7 shrink-0 place-items-center rounded-md text-rail-muted hover:bg-rail-raise hover:text-rail-fg max-md:hidden"
        :aria-label="t('sidebar.collapse')"
        :data-tip="t('sidebar.collapse')"
        @click="emit('collapse')"
      >
        <Icon name="sidebar" />
      </button>
    </div>

    <div class="flex flex-col gap-0.5 px-2.5 pb-2">
      <div class="relative mb-1 flex items-center">
        <Icon name="search" :size="15" class="pointer-events-none absolute left-2.5 text-rail-faint" />
        <input
          v-model="query"
          type="search"
          :placeholder="t('sidebar.search')"
          :aria-label="t('sidebar.search')"
          class="h-8 w-full rounded-lg border border-transparent bg-rail-raise pr-7 pl-8 text-[13px] text-rail-fg placeholder:text-rail-faint focus:border-accent focus:outline-none"
        />
        <button
          v-if="query"
          type="button"
          class="absolute right-1 grid size-6 place-items-center rounded-sm text-rail-muted hover:bg-rail-active hover:text-rail-fg"
          :aria-label="t('sidebar.clearSearch')"
          @click="query = ''"
        >
          <Icon name="close" :size="13" />
        </button>
      </div>

      <div v-for="r in navRows" :key="r.key" class="group/nav relative">
        <button
          type="button"
          class="flex h-8 w-full items-center gap-2.5 rounded-lg px-2.5 text-left text-[13px] transition-colors duration-100"
          :class="navClass(r.key, r.count)"
          :aria-pressed="filter === r.key"
          @click="filter = filter === r.key ? 'all' : r.key"
        >
          <StatusMark :status="r.key" />
          <span class="flex-1">{{ r.label }}</span>
          <span class="font-mono text-[11px] opacity-80">{{ r.count }}</span>
        </button>
      </div>
      <button
        v-if="waitingSessions.length > 0"
        type="button"
        class="flex h-7 items-center gap-1.5 rounded-lg px-2.5 pl-[30px] text-left text-xs text-waiting-ink hover:bg-rail-raise"
        @click="jumpNextWaiting"
      >
        <span>{{ t('sidebar.nextWaiting') }}</span>
        <Icon name="chevron" :size="12" />
      </button>
    </div>

    <p class="px-4 pt-2 pb-1.5 text-xs font-medium text-rail-faint">{{ t('sidebar.machines') }}</p>

    <div class="scroll-thin flex-1 overflow-y-auto px-2.5 pb-4">
      <div v-if="hasActiveFilter && visibleSessions.length === 0" class="px-3 py-6 text-center text-[13px] text-rail-muted">
        <p class="mb-2">{{ t('sidebar.noMatch') }}</p>
        <Btn size="sm" @click="(filter = 'all'), (query = '')">{{ t('sidebar.resetFilter') }}</Btn>
      </div>

      <section v-for="g in groups" :key="g.machine.id" class="mb-2" :style="{ '--host': g.machine.color }">
        <div class="flex h-9 items-center rounded-lg border border-rail-line bg-rail-raise pr-1 hover:border-line-strong">
          <button
            type="button"
            class="flex h-full min-w-0 flex-1 items-center gap-2 rounded-l-lg pl-2.5 text-left text-[13px]"
            :aria-expanded="!collapsed[g.machine.id]"
            @click="collapsed[g.machine.id] = !collapsed[g.machine.id]"
          >
            <Icon name="server" :size="15" class="shrink-0 text-host" />
            <span class="shrink-0 font-semibold">{{ machineLabel(g.machine) }}</span>
            <span class="min-w-0 truncate font-mono text-[11px] text-rail-faint">{{ g.machine.address }}</span>
            <span class="mr-1 ml-auto shrink-0 rounded-full border border-rail-line px-1.5 font-mono text-[11px] text-rail-muted">{{ g.count }}</span>
          </button>
          <button
            type="button"
            class="grid size-7 shrink-0 place-items-center rounded-md text-rail-muted hover:bg-rail-active hover:text-rail-fg"
            :aria-label="t('newSession.titleOn', { machine: machineLabel(g.machine) })"
            :data-tip="t('newSession.titleOn', { machine: machineLabel(g.machine) })"
            @click="emit('newSession', { machineId: g.machine.id })"
          >
            <Icon name="plus" :size="15" />
          </button>
        </div>

        <template v-if="!collapsed[g.machine.id]">
          <p v-if="g.folders.length === 0" class="px-3 py-2 text-[12.5px] text-rail-faint">{{ t('sidebar.noSessions') }}</p>
          <div v-for="f in g.folders" :key="f.cwd" class="mt-1.5">
            <div class="group/folder flex h-7 items-center pr-1 text-[13px] font-medium text-rail-fg">
              <button
                type="button"
                class="flex h-full min-w-0 flex-1 items-center gap-1.5 rounded-md pl-1 text-left hover:bg-rail-raise"
                :aria-expanded="!collapsed[folderKey(g.machine.id, f.cwd)]"
                :data-tip="f.cwd"
                @click="collapsed[folderKey(g.machine.id, f.cwd)] = !collapsed[folderKey(g.machine.id, f.cwd)]"
              >
                <Icon
                  name="chevron"
                  :size="11"
                  class="shrink-0 text-rail-faint transition-transform duration-150 motion-reduce:transition-none"
                  :class="collapsed[folderKey(g.machine.id, f.cwd)] ? '' : 'rotate-90'"
                />
                <Icon name="folder" :size="14" class="shrink-0 text-rail-faint" />
                <span class="min-w-0 truncate">{{ f.name }}</span>
                <span v-if="collapsed[folderKey(g.machine.id, f.cwd)]" class="shrink-0 font-mono text-[11px] font-normal text-rail-faint">{{ f.list.length }}</span>
              </button>
              <button
                type="button"
                class="grid size-6 shrink-0 place-items-center rounded-md text-rail-muted opacity-0 group-hover/folder:opacity-100 hover:bg-rail-raise hover:text-rail-fg focus-visible:opacity-100 max-md:opacity-100"
                :aria-label="t('sidebar.newInFolder', { folder: f.name })"
                :data-tip="t('sidebar.newInFolder', { folder: f.name })"
                @click="emit('newSession', { machineId: g.machine.id, cwd: f.cwd })"
              >
                <Icon name="plus" :size="14" />
              </button>
            </div>
            <ul v-if="!collapsed[folderKey(g.machine.id, f.cwd)]" class="flex flex-col gap-1.5 pt-0.5 pl-[22px]">
              <li v-for="s in f.list" :key="s.id" class="group relative">
                <div v-if="renamingId === s.id" class="rounded-lg border border-accent bg-accent-tint px-2 py-1.5">
                  <input
                    :id="`rename-${s.id}`"
                    v-model="draft"
                    maxlength="80"
                    class="h-7 w-full rounded-md border border-rail-line bg-rail px-2 text-[13px] text-rail-fg placeholder:text-rail-faint focus:border-accent focus:outline-none"
                    :placeholder="s.title ?? t('session.untitled')"
                    :aria-label="t('sidebar.nameLabel')"
                    @keydown.enter.prevent="commitRename(s)"
                    @keydown.esc.prevent="renamingId = null"
                    @blur="commitRename(s)"
                  />
                  <p class="mt-1 px-0.5 text-[11px] text-rail-faint">{{ t('sidebar.nameHint') }}</p>
                </div>
                <button
                  v-else
                  type="button"
                  class="flex w-full flex-col gap-1 rounded-lg border px-2.5 py-2 text-left text-[13px] transition-colors duration-100"
                  :class="cardClass(s)"
                  :aria-current="s.id === selectedId ? 'true' : undefined"
                  :data-tip="`${title(s)} (${t(`status.${s.status}`)})`"
                  @click="emit('select', s.id)"
                  @dblclick="startRename(s)"
                >
                  <span class="flex w-full items-center gap-2">
                    <StatusMark :status="s.status" />
                    <span class="min-w-0 flex-1 truncate" :class="titleClass(s)">{{ title(s) }}</span>
                    <span class="shrink-0 font-mono text-[11px] text-rail-faint group-hover:invisible">{{ ago(s.updatedAt, now) }}</span>
                  </span>
                  <span class="flex w-full min-w-0 items-center gap-1.5 pl-[18px] text-[11.5px] text-rail-muted">
                    <AgentLogo :kind="s.agent" :size="12" class="text-rail-faint" />
                    <span class="shrink-0">{{ s.agentName }}</span>
                    <span
                      v-if="s.worktree"
                      class="ml-1 inline-flex min-w-0 shrink items-center gap-1 rounded border border-rail-line px-1 font-mono text-[10.5px] leading-4"
                      :data-tip="t('sidebar.worktree', { path: s.cwd })"
                    >
                      <Icon name="folder" :size="11" class="shrink-0 text-rail-faint" />
                      <span class="truncate">{{ s.worktree }}</span>
                    </span>
                    <template v-if="s.branch">
                      <Icon name="branch" :size="12" class="ml-1 text-rail-faint" />
                      <span class="min-w-0 truncate font-mono">{{ s.branch }}</span>
                    </template>
                  </span>
                </button>
                <div v-if="renamingId !== s.id" class="absolute top-1.5 right-1.5 hidden gap-0.5 group-focus-within:flex group-hover:flex">
                  <button
                    type="button"
                    :class="cardAction"
                    :aria-label="t('sidebar.rename', { title: title(s) })"
                    :data-tip="t('sidebar.rename', { title: title(s) })"
                    @click="startRename(s)"
                  >
                    <Icon name="pencil" :size="13" />
                  </button>
                  <button
                    type="button"
                    :class="[cardAction, 'hover:text-error']"
                    :aria-label="t('sidebar.remove', { title: title(s) })"
                    :data-tip="t('sidebar.remove', { title: title(s) })"
                    @click="emit('remove', s.id)"
                  >
                    <Icon name="close" :size="13" />
                  </button>
                </div>
              </li>
            </ul>
          </div>
        </template>
      </section>
    </div>

    <div class="flex items-center gap-0.5 border-t border-rail-line px-2.5 py-2">
      <button type="button" :class="footBtn" :aria-label="t('settings.title')" :data-tip="t('settings.title')" @click="emit('openSettings')">
        <Icon name="settings" />
      </button>
      <button
        type="button"
        :class="footBtn"
        :aria-label="t('sidebar.theme')"
        :data-tip="theme === 'monokai' ? t('sidebar.light') : 'Monokai'"
        @click="theme = theme === 'monokai' ? 'light' : 'monokai'"
      >
        <Icon :name="theme === 'monokai' ? 'sun' : 'moon'" />
      </button>
      <button
        type="button"
        :class="footBtn"
        :aria-label="t('sidebar.language')"
        :data-tip="nextLocale.label"
        @click="locale = nextLocale.key"
      >
        <Icon name="language" />
      </button>
      <span class="ml-auto pr-1.5 font-mono text-[11px] text-rail-faint" :data-tip="t('settings.title')">{{ t('sidebar.agentCount', { n: agentCount }) }}</span>
    </div>
    <div
      role="separator"
      aria-orientation="vertical"
      tabindex="0"
      :aria-label="t('sidebar.resize')"
      :aria-valuenow="width"
      :aria-valuemin="SIDEBAR_WIDTH.min"
      :aria-valuemax="SIDEBAR_WIDTH.max"
      :data-tip="t('sidebar.resize')"
      class="group/handle absolute inset-y-0 -right-1 z-10 w-2 cursor-col-resize outline-none max-md:hidden"
      @pointerdown="startResize"
      @dblclick="width = SIDEBAR_WIDTH.initial"
      @keydown="onResizeKey"
    >
      <span
        class="absolute inset-y-0 left-1/2 w-0.5 -translate-x-1/2 bg-accent transition-opacity duration-100 group-hover/handle:opacity-100 group-focus-visible/handle:opacity-100 motion-reduce:transition-none"
        :class="resizing ? 'opacity-100' : 'opacity-0'"
      />
    </div>
  </nav>
</template>
