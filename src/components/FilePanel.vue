<script setup lang="ts">
import { computed, nextTick, reactive, ref, useTemplateRef, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { api } from '../api';
import { ancestorsWithin, baseName, fileKey, isWithin, parentOf, parseKey } from '../files';
import { machineLabel } from '../i18n';
import type { Choice, Machine, Session } from '../types';
import { useFileTabs, type TreeRoot } from '../useFileTabs';
import Icon from './Icon.vue';
import Select from './Select.vue';
import TreeNode, { type Listing } from './TreeNode.vue';

const props = defineProps<{ machines: Machine[]; session?: Session; refreshTick: number }>();
const emit = defineEmits<{ opened: []; close: [] }>();
const { t } = useI18n();
const files = useFileTabs();
const { state } = files;

/** Home folder and drives of each machine */
const places = reactive<Record<string, { home: string; roots: string[] }>>({});
// The panel can open before the machine list arrives
watch(
  () => props.machines.map((m) => m.id),
  (ids) =>
    ids.forEach(async (id) => {
      if (places[id]) return;
      try {
        const d = await api.dirs(id);
        places[id] = { home: d.path, roots: d.roots };
      } catch {
        // The machine is unreachable; it just has no shortcuts
      }
    }),
  { immediate: true },
);

const fallback = computed<TreeRoot | null>(() => {
  const m = props.machines.find((x) => x.local) ?? props.machines[0];
  return m && places[m.id] ? { machineId: m.id, path: places[m.id].home } : null;
});
const root = computed<TreeRoot | null>(
  () => state.root ?? (props.session ? { machineId: props.session.machineId, path: props.session.cwd } : fallback.value),
);

const SESSION = 'session';
const placeOptions = computed<Choice[]>(() => {
  const many = props.machines.length > 1;
  const opts: Choice[] = props.session ? [{ id: SESSION, label: t('files.thisConversation'), description: props.session.cwd }] : [];
  for (const m of props.machines) {
    const p = places[m.id];
    if (!p) continue;
    const prefix = many ? `${machineLabel(m)} · ` : '';
    opts.push({ id: fileKey(m.id, p.home), label: prefix + t('files.home'), description: p.home });
    for (const r of p.roots) opts.push({ id: fileKey(m.id, r), label: prefix + r });
  }
  if (state.root && !opts.some((o) => o.id === fileKey(state.root!.machineId, state.root!.path))) {
    opts.unshift({ id: fileKey(state.root.machineId, state.root.path), label: baseName(state.root.path), description: state.root.path });
  }
  return opts;
});
const placeValue = computed(() => (state.root ? fileKey(state.root.machineId, state.root.path) : props.session ? SESSION : null));
function pickPlace(id: string | null) {
  if (!id) return;
  files.setRoot(id === SESSION ? null : parseKey(id));
}

const listings = reactive<Record<string, Listing>>({});
const refreshing = ref(false);

async function load(path: string) {
  const r = root.value;
  if (!r) return;
  listings[path] = { entries: listings[path]?.entries, loading: true };
  try {
    const entries = await api.files(r.machineId, path);
    if (root.value === r) listings[path] = { entries, loading: false };
  } catch (e) {
    if (root.value === r) listings[path] = { error: (e as Error).message, loading: false };
  }
}

/** The root and every expanded folder under it */
function shown(): string[] {
  const r = root.value;
  if (!r) return [];
  const below = [...state.expanded].map(parseKey).filter((k) => k.machineId === r.machineId && k.path !== r.path && isWithin(r.path, k.path));
  return [r.path, ...below.map((k) => k.path)];
}

watch(
  () => root.value && fileKey(root.value.machineId, root.value.path),
  () => {
    for (const k of Object.keys(listings)) delete listings[k];
  },
);
watch(
  () => [root.value?.machineId, root.value?.path, ...state.expanded],
  () => {
    for (const path of shown()) if (!listings[path]) void load(path);
  },
  { immediate: true },
);

async function refresh() {
  refreshing.value = true;
  const keep = shown();
  for (const k of Object.keys(listings)) if (!keep.includes(k)) delete listings[k];
  await Promise.all(keep.map(load));
  refreshing.value = false;
}
watch(() => props.refreshTick, refresh);

// Show the open file in the tree
watch(
  () => state.active,
  (key) => {
    const r = root.value;
    if (!key || !r) return;
    const { machineId, path } = parseKey(key);
    if (machineId === r.machineId) files.expand(ancestorsWithin(r.path, path).map((p) => fileKey(machineId, p)));
  },
  { immediate: true },
);

const up = computed(() => (root.value ? parentOf(root.value.path) : null));
function goUp() {
  if (root.value && up.value) files.setRoot({ machineId: root.value.machineId, path: up.value });
}

const goToOpen = ref(false);
const goToText = ref('');
const goToError = ref('');
const goToInput = useTemplateRef<HTMLInputElement>('goToInput');
async function toggleGoTo() {
  goToOpen.value = !goToOpen.value;
  goToError.value = '';
  goToText.value = root.value?.path ?? '';
  await nextTick();
  goToInput.value?.select();
}
async function goTo() {
  const r = root.value;
  if (!r || !goToText.value.trim()) return;
  try {
    const d = await api.dirs(r.machineId, goToText.value.trim());
    files.setRoot({ machineId: r.machineId, path: d.path });
    goToOpen.value = false;
  } catch (e) {
    goToError.value = (e as Error).message;
  }
}

const tree = computed(() => (root.value ? listings[root.value.path] : undefined));
const iconBtn =
  'inline-grid size-7 shrink-0 place-items-center rounded-md text-muted transition-colors duration-100 enabled:hover:bg-sunken enabled:hover:text-fg disabled:opacity-40';
</script>

<template>
  <aside class="flex min-h-0 flex-col border-l border-line bg-surface" :aria-label="t('files.title')">
    <header class="shrink-0 border-b border-line px-1.5 pt-1.5 pb-1">
      <div class="flex items-center gap-0.5">
        <div class="min-w-0 flex-1">
          <Select
            variant="chip"
            size="sm"
            icon="folder"
            :model-value="placeValue"
            :options="placeOptions"
            :label="t('files.place')"
            :placeholder="t('files.loading')"
            @update:model-value="pickPlace"
          />
        </div>
        <button type="button" :class="iconBtn" :aria-label="t('files.goUp')" :data-tip="t('files.goUp')" :disabled="!up" @click="goUp">
          <Icon name="arrowUp" :size="14" />
        </button>
        <button
          type="button"
          :class="[iconBtn, goToOpen ? 'bg-sunken text-fg' : '']"
          :aria-label="t('files.goTo')"
          :aria-expanded="goToOpen"
          :data-tip="t('files.goTo')"
          :disabled="!root"
          @click="toggleGoTo"
        >
          <Icon name="pencil" :size="13" />
        </button>
        <button type="button" :class="iconBtn" :aria-label="t('files.refresh')" :data-tip="t('files.refresh')" :disabled="refreshing || !root" @click="refresh">
          <span v-if="refreshing" class="mark mark-working" aria-hidden="true" />
          <Icon v-else name="refresh" :size="14" />
        </button>
        <button type="button" :class="iconBtn" :aria-label="t('files.hide')" :data-tip="t('files.hide')" @click="emit('close')">
          <Icon name="close" :size="14" />
        </button>
      </div>
      <form v-if="goToOpen" class="mt-1 px-1 pb-1" @submit.prevent="goTo" @keydown.esc="goToOpen = false">
        <input
          ref="goToInput"
          v-model="goToText"
          class="h-7 w-full rounded-md border border-line bg-bg px-2 font-mono text-[12px] text-fg outline-none focus:border-accent"
          :aria-label="t('files.goTo')"
          :placeholder="t('files.goToPlaceholder')"
          spellcheck="false"
          autocomplete="off"
        />
        <p v-if="goToError" class="mt-1 text-[12px] text-error" role="alert">{{ goToError }}</p>
      </form>
      <p v-else-if="root" class="truncate px-2 pb-0.5 text-left font-mono text-[11px] text-faint [direction:rtl]" :data-tip="root.path">
        <bdi>{{ root.path }}</bdi>
      </p>
    </header>

    <div class="scroll-thin min-h-0 flex-1 overflow-auto px-1.5 py-1.5">
      <p v-if="tree?.error" class="px-2 py-1.5 text-[12.5px] text-error" role="alert">{{ tree.error }}</p>
      <p v-else-if="!tree?.entries" class="px-2 py-1.5 text-[12.5px] text-faint">{{ t('files.loading') }}</p>
      <p v-else-if="tree.entries.length === 0" class="px-2 py-1.5 text-[12.5px] text-faint">{{ t('files.empty') }}</p>
      <ul v-else-if="root" role="tree" :aria-label="root.path">
        <TreeNode
          v-for="entry in tree.entries"
          :key="entry.path"
          :machine-id="root.machineId"
          :entry="entry"
          :depth="0"
          :listings="listings"
          :expanded="state.expanded"
          :active="state.active"
          @toggle="(k) => files.toggleFolder(k)"
          @open="(k, pin) => (files.open(k, pin), emit('opened'))"
        />
      </ul>
    </div>
  </aside>
</template>
