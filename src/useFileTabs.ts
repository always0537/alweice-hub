import { reactive, watch } from 'vue';
import { nextActive, openTab, type FileTab } from './files';

const STORAGE_KEY = 'alweice-agent-hub-files';

export interface TreeRoot {
  machineId: string;
  path: string;
}

interface FilesState {
  /** Keys from fileKey(); shared by every conversation */
  tabs: FileTab[];
  /** Key of the file tab in front; null shows the conversation */
  active: string | null;
  /** Keys of the expanded folders in the tree */
  expanded: Set<string>;
  /** Top of the tree; null follows the selected conversation's folder */
  root: TreeRoot | null;
  panelOpen: boolean;
}

function readSaved(): FilesState {
  const empty: FilesState = { tabs: [], active: null, expanded: new Set(), root: null, panelOpen: false };
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') as Partial<Record<keyof FilesState, unknown>>;
    const tabs = Array.isArray(saved.tabs)
      ? saved.tabs.filter((t): t is FileTab => typeof t?.key === 'string' && typeof t?.pinned === 'boolean')
      : [];
    const active = typeof saved.active === 'string' && tabs.some((t) => t.key === saved.active) ? saved.active : null;
    const expanded = new Set(Array.isArray(saved.expanded) ? saved.expanded.filter((k): k is string => typeof k === 'string') : []);
    const r = saved.root as Partial<TreeRoot> | null | undefined;
    const root = typeof r?.machineId === 'string' && typeof r?.path === 'string' ? { machineId: r.machineId, path: r.path } : null;
    return { tabs, active, expanded, root, panelOpen: saved.panelOpen === true };
  } catch {
    return empty;
  }
}

const state = reactive<FilesState>(readSaved());

watch(
  () => ({ ...state, expanded: [...state.expanded] }),
  (snapshot) => {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(snapshot));
    } catch {
      // storage unavailable
    }
  },
  { deep: true },
);

const actions = {
  state,
  open(key: string, pin = false) {
    state.tabs = openTab(state.tabs, state.active, key, pin);
    state.active = key;
  },
  pin(key: string) {
    state.tabs = state.tabs.map((t) => (t.key === key ? { ...t, pinned: true } : t));
  },
  close(key: string) {
    state.active = nextActive(state.tabs, state.active, key);
    state.tabs = state.tabs.filter((t) => t.key !== key);
  },
  activate(key: string | null) {
    state.active = key;
  },
  toggleFolder(key: string) {
    if (!state.expanded.delete(key)) state.expanded.add(key);
  },
  expand(keys: string[]) {
    for (const k of keys) state.expanded.add(k);
  },
  setRoot(root: TreeRoot | null) {
    state.root = root;
  },
};

/** The open files and the tree, the same whichever conversation is selected */
export const useFileTabs = () => actions;

/** Tests only */
export function resetFileTabs() {
  Object.assign(state, { tabs: [], active: null, expanded: new Set(), root: null, panelOpen: false });
}
