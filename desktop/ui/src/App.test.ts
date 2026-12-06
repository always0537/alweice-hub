import { flushPromises, mount } from '@vue/test-utils';
import { beforeEach, expect, test, vi } from 'vitest';
import type { HubState } from './hub-state.ts';

const calls: string[] = [];
let eventDuringInvoke: HubState | null = null;
let handler: ((e: { payload: HubState }) => void) | null = null;
const running: HubState = {
  kind: 'running',
  core: { version: '0.2.0', api: 1, port: 7801, atLogin: false },
  log: String.raw`C:\data\logs\hub.log`,
};

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async (cmd: string) => {
    calls.push(cmd);
    if (cmd !== 'hub_state') return undefined;
    if (eventDuringInvoke) {
      handler?.({ payload: eventDuringInvoke });
      return { ...running, kind: 'loading' };
    }
    return running;
  }),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async (_event: string, h: (e: { payload: HubState }) => void) => {
    calls.push('listen');
    handler = h;
    return () => {};
  }),
}));

const { default: App } = await import('./App.vue');

beforeEach(() => {
  calls.length = 0;
  handler = null;
  eventDuringInvoke = null;
});

test('listens first, then asks for the state, then follows events', async () => {
  const wrapper = mount(App);
  expect(wrapper.get('h1').text()).toBe('Checking the core…');
  await flushPromises();
  expect(calls).toEqual(['listen', 'hub_state']);
  expect(wrapper.get('h1').text()).toBe('The core is running');
  expect(wrapper.text()).toContain('http://127.0.0.1:7801');

  handler?.({ payload: { ...running, kind: 'startFailed' } });
  await flushPromises();
  expect(wrapper.get('h1').text()).toBe('The core keeps stopping');
  expect(wrapper.get('h1').classes()).toContain('bad');
  expect(wrapper.text()).toContain(String.raw`C:\data\logs\hub.log`);
});

test('an event that arrives while hub_state is answering wins over its older answer', async () => {
  eventDuringInvoke = running;
  const wrapper = mount(App);
  await flushPromises();
  expect(wrapper.get('h1').text()).toBe('The core is running');
});
