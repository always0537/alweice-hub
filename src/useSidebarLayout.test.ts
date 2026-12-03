// @vitest-environment happy-dom
import { nextTick } from 'vue';
import { beforeEach, describe, expect, it } from 'vitest';
import { clampWidth, SIDEBAR_WIDTH, useSidebarLayout } from './useSidebarLayout';

const KEY = 'alweice-agent-hub-sidebar';

beforeEach(() => localStorage.clear());

describe('clampWidth', () => {
  it('keeps the width within bounds and whole', () => {
    expect(clampWidth(100)).toBe(SIDEBAR_WIDTH.min);
    expect(clampWidth(9999)).toBe(SIDEBAR_WIDTH.max);
    expect(clampWidth(300.6)).toBe(301);
  });
});

describe('useSidebarLayout', () => {
  it('starts expanded at the initial width', () => {
    const { width, collapsed } = useSidebarLayout();
    expect(width.value).toBe(SIDEBAR_WIDTH.initial);
    expect(collapsed.value).toBe(false);
  });

  it('remembers width and collapsed state', async () => {
    const a = useSidebarLayout();
    a.width.value = 360;
    a.collapsed.value = true;
    await nextTick();
    const b = useSidebarLayout();
    expect(b.width.value).toBe(360);
    expect(b.collapsed.value).toBe(true);
  });

  it('ignores a broken or out-of-range saved value', () => {
    localStorage.setItem(KEY, '{bad');
    expect(useSidebarLayout().width.value).toBe(SIDEBAR_WIDTH.initial);
    localStorage.setItem(KEY, JSON.stringify({ width: 5000, collapsed: 'yes' }));
    const { width, collapsed } = useSidebarLayout();
    expect(width.value).toBe(SIDEBAR_WIDTH.max);
    expect(collapsed.value).toBe(false);
  });
});
