// After a reconnect the whole list is fetched again to make up for missed events.
// An ended conversation's content is read from the agent each time it is opened, which can take seconds.
import { onScopeDispose, ref } from 'vue';
import { api } from './api';
import { i18n } from './i18n';
import type { HubEvent, Item, Session } from './types';

export function useSessions() {
  const sessions = ref<Session[]>([]);
  /** Only conversations that have been opened */
  const items = ref<Record<string, Item[]>>({});
  const itemErrors = ref<Record<string, string>>({});
  const isLive = (id: string) => {
    const st = sessions.value.find((x) => x.id === id)?.status;
    return !!st && st !== 'ended' && st !== 'error';
  };
  const connected = ref(false);
  const error = ref('');

  function upsert(s: Session) {
    const i = sessions.value.findIndex((x) => x.id === s.id);
    if (i >= 0) sessions.value[i] = s;
    else sessions.value = [s, ...sessions.value];
  }

  async function refresh() {
    try {
      sessions.value = await api.sessions();
      error.value = '';
      // Ended ones are reloaded on next open; reading agy history spawns a process
      const live = Object.keys(items.value).filter(isLive);
      await Promise.all(live.map(async (id) => (items.value[id] = await api.items(id).catch(() => items.value[id]))));
    } catch (e) {
      error.value = (e as Error).message;
    }
  }

  const loading = new Map<string, number>();
  let token = 0;
  async function loadItems(id: string) {
    if (items.value[id] && isLive(id)) return;
    const mine = ++token;
    loading.set(id, mine);
    try {
      const list = await api.items(id);
      if (loading.get(id) !== mine) return;
      items.value[id] = list;
      delete itemErrors.value[id];
    } catch (e) {
      if (loading.get(id) === mine) itemErrors.value[id] = (e as Error).message;
    }
  }

  function onEvent(e: HubEvent) {
    if (e.type === 'session') upsert(e.session);
    else if (e.type === 'removed') {
      sessions.value = sessions.value.filter((s) => s.id !== e.sessionId);
      delete items.value[e.sessionId];
    } else if (e.type === 'items') {
      items.value[e.sessionId] = e.items;
      delete itemErrors.value[e.sessionId];
    } else {
      const list = items.value[e.sessionId];
      if (!list) return;
      const i = list.findIndex((x) => x.id === e.item.id);
      if (i >= 0) list[i] = e.item;
      else list.push(e.item);
    }
  }

  const es = new EventSource('/api/events');
  es.onopen = () => {
    connected.value = true;
    void refresh();
  };
  es.onerror = () => (connected.value = false);
  es.onmessage = (m) => onEvent(JSON.parse(m.data) as HubEvent);
  onScopeDispose(() => es.close());

  return { sessions, items, itemErrors, connected, error, upsert, loadItems };
}

/** The name set in the Hub, else the agent's or first message's title */
export function sessionTitle(s: Pick<Session, 'name' | 'title'>) {
  return s.name || s.title || i18n.global.t('session.untitled');
}

export function ago(ts: number, now: number) {
  const { t, d } = i18n.global;
  const sec = Math.max(0, (now - ts) / 1000);
  if (sec < 60) return t('time.justNow');
  if (sec < 3600) return t('time.minutesAgo', { n: Math.floor(sec / 60) });
  const date = new Date(ts);
  const today = new Date(now);
  if (date.toDateString() === today.toDateString()) return t('time.hoursAgo', { n: Math.floor(sec / 3600) });
  today.setDate(today.getDate() - 1);
  if (date.toDateString() === today.toDateString()) return t('time.yesterday');
  return d(date, { month: 'numeric', day: 'numeric' });
}
