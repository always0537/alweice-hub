<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { locales, machineLabel } from '../i18n';
import Btn from './Btn.vue';
import { ago } from '../sessions';
import type { Theme } from '../theme';
import type { Machine, Session } from '../types';
import Icon from './Icon.vue';
import StatusMark from './StatusMark.vue';

const props = defineProps<{ machines: Machine[]; sessions: Session[]; selectedId: string; agentCount: number }>();
const theme = defineModel<Theme>('theme', { required: true });
const emit = defineEmits<{ select: [id: string]; remove: [id: string]; newSession: []; openSettings: [] }>();
const { t, locale } = useI18n();

type TriageFilter = 'all' | 'waiting' | 'working';
const filter = ref<TriageFilter>('all');
const query = ref('');
const collapsed = ref<Record<string, boolean>>({});
const now = ref(Date.now());
const tick = setInterval(() => (now.value = Date.now()), 30000);
onBeforeUnmount(() => clearInterval(tick));

const waitingSessions = computed(() => props.sessions.filter((s) => s.status === 'waiting'));
const workingCount = computed(() => props.sessions.filter((s) => s.status === 'working').length);
const machineById = computed(() => new Map(props.machines.map((m) => [m.id, m])));
const normalizedQuery = computed(() => query.value.trim().toLowerCase());
const hasActiveFilter = computed(() => filter.value !== 'all' || normalizedQuery.value.length > 0);

const visibleSessions = computed(() =>
  props.sessions.filter((s) => {
    if (filter.value === 'waiting' && s.status !== 'waiting') return false;
    if (filter.value === 'working' && s.status !== 'working') return false;
    const q = normalizedQuery.value;
    if (!q) return true;
    const m = machineById.value.get(s.machineId);
    const machineName = m ? machineLabel(m) : '';
    return [title(s), s.cwd, s.agentName, machineName].some((x) => x.toLowerCase().includes(q));
  }),
);

const groups = computed(() =>
  props.machines
    // By creation time, so busy sessions don't keep jumping around
    .map((m) => ({ machine: m, list: visibleSessions.value.filter((s) => s.machineId === m.id).sort((a, b) => b.createdAt - a.createdAt) }))
    .filter((g) => !hasActiveFilter.value || g.list.length > 0),
);

const tabs = computed(() => [
  { key: 'all' as const, label: t('sidebar.all'), count: props.sessions.length },
  { key: 'waiting' as const, label: t('status.waiting'), count: waitingSessions.value.length },
  { key: 'working' as const, label: t('status.working'), count: workingCount.value },
]);

function tabClass(key: TriageFilter) {
  const active = filter.value === key;
  if (key === 'waiting' && active) return 'bg-waiting-tint text-waiting-ink shadow-[inset_0_0_0_1px_var(--waiting-border)]';
  if (active) return 'bg-rail-active text-rail-fg shadow-rail';
  if (key === 'waiting' && waitingSessions.value.length > 0) return 'text-waiting hover:text-rail-fg';
  return 'text-rail-muted hover:text-rail-fg';
}

function rowClass(s: Session) {
  const active = s.id === props.selectedId;
  const waiting = s.status === 'waiting';
  return [
    active ? 'bg-rail-active' : 'hover:bg-rail-raise',
    waiting && active
      ? 'shadow-[inset_3px_0_0_var(--waiting),var(--sh-rail)]'
      : waiting
        ? 'shadow-[inset_3px_0_0_var(--waiting)]'
        : active
          ? 'shadow-rail'
          : '',
  ];
}

function titleClass(s: Session) {
  if (s.status === 'waiting') return 'text-rail-waiting-fg font-semibold';
  if (s.status === 'ended') return 'text-rail-faint';
  return 'text-rail-fg';
}

function jumpNextWaiting() {
  const list = waitingSessions.value;
  if (list.length === 0) return;
  const i = list.findIndex((s) => s.id === props.selectedId);
  emit('select', list[(i + 1) % list.length].id);
}

const title = (s: Session) => s.title ?? t('session.untitled');

function basename(p: string) {
  return p.split(/[\\/]/).filter(Boolean).pop() ?? p;
}

const segment = 'grid gap-1 rounded-lg border border-rail-line bg-[color-mix(in_srgb,var(--rail-raise)_75%,var(--rail-bg))] p-[3px]';
const segmentBtn = 'inline-flex items-center justify-center rounded-md font-medium whitespace-nowrap transition-[background-color,color,box-shadow] duration-150';
</script>

<template>
  <nav class="flex min-h-0 flex-col border-r border-rail-line bg-rail text-rail-fg" :aria-label="t('sidebar.label')">
    <div class="flex items-center justify-between pt-3.5 pr-3 pb-2.5 pl-4">
      <span class="inline-flex items-center gap-2 text-[15px] font-semibold tracking-[0.04em]">
        <Icon name="brand" class="text-accent" />
        <span>Alweice Agent Hub</span>
      </span>
      <button
        type="button"
        class="inline-flex items-center gap-1.5 rounded-lg border border-rail-line bg-rail-raise px-2.5 py-[5px] text-[13px] font-medium transition-colors duration-150 hover:border-line-strong hover:bg-rail-active"
        @click="emit('newSession')"
      >
        <Icon name="plus" />
        {{ t('sidebar.new') }}
      </button>
    </div>

    <div class="flex flex-col gap-2 border-b border-rail-line px-3 pt-0.5 pb-3">
      <div :class="[segment, 'grid-cols-3']" role="group" :aria-label="t('sidebar.filter')">
        <button
          v-for="t in tabs"
          :key="t.key"
          type="button"
          :class="[segmentBtn, 'gap-[5px] px-1 py-[5px] text-xs', tabClass(t.key)]"
          :aria-pressed="filter === t.key"
          @click="filter = t.key"
        >
          {{ t.label }}
          <span class="font-mono text-[11px] opacity-85">{{ t.count }}</span>
        </button>
      </div>

      <button
        v-if="waitingSessions.length > 0"
        type="button"
        class="flex w-full items-center gap-2 rounded-lg border border-waiting-border bg-waiting-tint px-2.5 py-1.5 text-left text-[12.5px] font-medium text-waiting-ink transition-[filter] duration-150 hover:brightness-106"
        @click="jumpNextWaiting"
      >
        <StatusMark status="waiting" />
        <span>{{ t('sidebar.nextWaiting') }}</span>
        <Icon name="chevron" :size="14" class="ml-auto" />
      </button>

      <div class="relative flex items-center">
        <Icon name="search" :size="14" class="pointer-events-none absolute left-[9px] text-rail-faint" />
        <input
          v-model="query"
          type="search"
          :placeholder="t('sidebar.search')"
          :aria-label="t('sidebar.search')"
          class="h-[30px] w-full rounded-lg border border-rail-line bg-rail-raise pr-7 pl-[29px] text-[12.5px] text-rail-fg placeholder:text-rail-faint focus:border-accent focus:outline-none"
        />
        <button
          v-if="query"
          type="button"
          class="absolute right-1 grid size-[22px] place-items-center rounded-sm text-rail-muted hover:bg-rail-active hover:text-rail-fg"
          :aria-label="t('sidebar.clearSearch')"
          @click="query = ''"
        >
          <Icon name="close" :size="13" />
        </button>
      </div>
    </div>

    <div class="scroll-thin flex-1 overflow-y-auto px-2 pt-1.5 pb-[18px]">
      <div v-if="visibleSessions.length === 0" class="px-3.5 py-7 text-center text-[13px] text-rail-muted">
        <p class="mb-2">{{ t('sidebar.noMatch') }}</p>
        <Btn v-if="hasActiveFilter" size="sm" @click="(filter = 'all'), (query = '')">{{ t('sidebar.resetFilter') }}</Btn>
      </div>

      <section
        v-for="(g, gi) in groups"
        v-else
        :key="g.machine.id"
        :class="gi === 0 ? 'mt-1' : 'mt-3'"
        :style="{ '--host': g.machine.color }"
      >
        <button
          type="button"
          class="mb-[3px] flex w-full items-center gap-[7px] rounded-sm px-2 py-1 text-left text-xs font-medium text-rail-muted hover:bg-rail-raise hover:text-rail-fg"
          :aria-expanded="!collapsed[g.machine.id]"
          @click="collapsed[g.machine.id] = !collapsed[g.machine.id]"
        >
          <Icon
            name="chevron"
            :size="13"
            class="text-rail-faint transition-transform duration-150 motion-reduce:transition-none"
            :class="collapsed[g.machine.id] ? '' : 'rotate-90'"
          />
          <span class="size-2 shrink-0 rounded-[2px] bg-host" />
          <span class="shrink-0 font-semibold text-rail-fg">{{ machineLabel(g.machine) }}</span>
          <span class="truncate font-mono text-[11px] font-normal text-rail-faint">{{ g.machine.address }}</span>
          <span class="ml-auto shrink-0 rounded-full bg-rail-raise px-[5px] font-mono text-[11px] text-rail-muted">{{ g.list.length }}</span>
        </button>

        <template v-if="!collapsed[g.machine.id]">
          <p v-if="g.list.length === 0" class="py-1 pr-2.5 pl-7 text-[12.5px] text-rail-faint">{{ t('sidebar.noSessions') }}</p>
          <ul class="flex flex-col gap-0.5">
            <li v-for="s in g.list" :key="s.id" class="group relative">
              <button
                type="button"
                class="flex w-full items-start gap-2.5 rounded-lg px-2.5 py-2 text-left transition-[background-color,box-shadow] duration-100"
                :class="rowClass(s)"
                :aria-current="s.id === selectedId ? 'true' : undefined"
                :data-tip="`${title(s)} (${t(`status.${s.status}`)})`"
                @click="emit('select', s.id)"
              >
                <StatusMark :status="s.status" class="mt-[5px]" />
                <span class="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span class="truncate text-[13.5px]" :class="titleClass(s)">{{ title(s) }}</span>
                  <span class="flex gap-2 text-xs" :class="s.status === 'ended' ? 'text-rail-faint' : 'text-rail-muted'">
                    <span class="truncate font-mono text-[11.5px]">{{ basename(s.cwd) }}</span>
                    <span class="truncate">{{ s.agentName }}</span>
                    <span class="ml-auto shrink-0">{{ ago(s.updatedAt, now) }}</span>
                  </span>
                </span>
              </button>
              <button
                type="button"
                class="absolute top-[7px] right-1.5 hidden place-items-center rounded-sm bg-rail-active p-1 text-rail-muted group-hover:grid hover:text-error focus-visible:grid"
                :aria-label="t('sidebar.remove', { title: title(s) })"
                :data-tip="t('sidebar.remove', { title: title(s) })"
                @click="emit('remove', s.id)"
              >
                <Icon name="close" />
              </button>
            </li>
          </ul>
        </template>
      </section>
    </div>

    <div class="flex flex-col gap-2 border-t border-rail-line px-3 py-2.5">
      <button
        type="button"
        class="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-[13px] text-rail-muted transition-colors duration-150 hover:bg-rail-raise hover:text-rail-fg"
        @click="emit('openSettings')"
      >
        <Icon name="settings" :size="14" />
        <span class="flex-1">{{ t('settings.title') }}</span>
        <span class="font-mono text-[11px] text-rail-faint">{{ agentCount }}</span>
      </button>
      <div :class="[segment, 'grid-cols-2']" role="group" :aria-label="t('sidebar.theme')">
        <button
          v-for="th in [{ key: 'monokai', label: 'Monokai', icon: 'moon' }, { key: 'light', label: t('sidebar.light'), icon: 'sun' }] as const"
          :key="th.key"
          type="button"
          :class="[
            segmentBtn,
            'gap-1.5 px-2 py-[5px] text-[12.5px]',
            theme === th.key ? 'bg-rail-active text-rail-fg shadow-rail' : 'text-rail-muted hover:text-rail-fg',
          ]"
          :aria-pressed="theme === th.key"
          @click="theme = th.key"
        >
          <Icon :name="th.icon" :size="14" />
          <span>{{ th.label }}</span>
        </button>
      </div>
      <div :class="[segment, 'grid-cols-2']" role="group" :aria-label="t('sidebar.language')">
        <button
          v-for="l in locales"
          :key="l.key"
          type="button"
          :lang="l.key"
          :class="[
            segmentBtn,
            'px-2 py-[5px] text-[12.5px]',
            locale === l.key ? 'bg-rail-active text-rail-fg shadow-rail' : 'text-rail-muted hover:text-rail-fg',
          ]"
          :aria-pressed="locale === l.key"
          @click="locale = l.key"
        >
          {{ l.label }}
        </button>
      </div>
    </div>
  </nav>
</template>
