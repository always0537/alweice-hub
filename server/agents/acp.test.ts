import { describe, expect, it, vi } from 'vitest';
import type { Item } from '../../src/types.ts';
import { acpSessionList, itemMapper, latest, type Latest } from './acp.ts';

function setup() {
  const items = new Map<string, Item>();
  const info = vi.fn();
  const map = itemMapper((item) => items.set(item.id, item), info);
  return { items: () => [...items.values()], info, map };
}

const chunk = (sessionUpdate: string, text: string) => ({ sessionUpdate, content: { type: 'text', text } });

describe('ACP itemMapper', () => {
  it('joins message chunks into one streaming text that a tool call ends', () => {
    const { items, map } = setup();
    map.update(chunk('agent_message_chunk', 'Hello '));
    map.update(chunk('agent_message_chunk', 'world'));
    expect(items()).toEqual([expect.objectContaining({ kind: 'text', text: 'Hello world', streaming: true })]);

    map.update({ sessionUpdate: 'tool_call', toolCallId: 'c1', kind: 'read', title: 'README.md', status: 'pending' });
    expect(items()[0]).toMatchObject({ kind: 'text', streaming: false });
    expect(items()[1]).toMatchObject({ kind: 'tool', id: 'tool-c1', toolKind: 'read', title: 'README.md', running: true });
  });

  it('updates a tool in place and keeps fields the update leaves out', () => {
    const { items, map } = setup();
    map.update({ sessionUpdate: 'tool_call', toolCallId: 'c1', kind: 'execute', title: 'ls', rawInput: { command: 'ls' } });
    map.update({
      sessionUpdate: 'tool_call_update',
      toolCallId: 'c1',
      status: 'completed',
      content: [{ type: 'content', content: { type: 'text', text: 'a.txt' } }],
    });
    expect(items()).toHaveLength(1);
    expect(items()[0]).toMatchObject({ title: 'ls', input: { command: 'ls' }, running: false, result: { text: 'a.txt', isError: false } });
  });

  it('marks a failed tool as an error', () => {
    const { items, map } = setup();
    map.update({ sessionUpdate: 'tool_call', toolCallId: 'c1', status: 'in_progress' });
    map.update({ sessionUpdate: 'tool_call_update', toolCallId: 'c1', status: 'failed', rawOutput: { output: 'boom' } });
    expect(items()[0]).toMatchObject({ running: false, result: { text: 'boom', isError: true } });
  });

  it('keeps one plan card per turn', () => {
    const { items, map } = setup();
    const plan = (status: string) => ({ sessionUpdate: 'plan', entries: [{ content: 'step', status }] });
    map.update(plan('pending'));
    map.update(plan('in_progress'));
    expect(items().filter((i) => i.kind === 'plan')).toHaveLength(1);
    expect(items()[0]).toMatchObject({ entries: [{ content: 'step', status: 'in_progress' }] });

    map.newTurn();
    map.update(plan('weird'));
    expect(items().filter((i) => i.kind === 'plan')).toHaveLength(2);
    expect(items()[1]).toMatchObject({ entries: [{ status: 'pending' }] });
  });

  it('separates replayed user messages from the reply', () => {
    const { items, map } = setup();
    map.update(chunk('user_message_chunk', 'hi'));
    map.update(chunk('agent_thought_chunk', 'thinking'));
    map.update(chunk('agent_message_chunk', 'hello'));
    expect(items().map((i) => i.kind)).toEqual(['user', 'thinking', 'text']);
  });

  it('reports mode and title changes', () => {
    const { info, map } = setup();
    map.update({ sessionUpdate: 'current_mode_update', currentModeId: 'auto' });
    map.update({ sessionUpdate: 'session_info_update', title: 'Fix login' });
    expect(info).toHaveBeenCalledWith({ mode: 'auto' });
    expect(info).toHaveBeenCalledWith({ title: 'Fix login' });
  });
});

describe('acpSessionList', () => {
  it('reads id, folder, title and time, turning /D:/ folders into D:/', () => {
    const r = {
      sessions: [
        { sessionId: 's1', cwd: '/D:/wc/proj', title: 'Fix login', updatedAt: '2026-12-01T10:00:00Z' },
        { sessionId: 's2', cwd: '/home/me/proj', title: '', updatedAt: 'not a date' },
        { sessionId: 's3', cwd: '/D:/wc/proj', updatedAt: '0001-01-01T00:00:00Z' },
        { sessionId: 's4' },
        { cwd: '/D:/wc/proj' },
      ],
    };
    expect(acpSessionList(r)).toEqual([
      { agentSessionId: 's1', cwd: 'D:/wc/proj', title: 'Fix login', updatedAt: Date.parse('2026-12-01T10:00:00Z') },
      { agentSessionId: 's2', cwd: '/home/me/proj', title: null, updatedAt: 0 },
      { agentSessionId: 's3', cwd: 'D:/wc/proj', title: null, updatedAt: 0 },
    ]);
  });

  it('returns nothing when the agent sends no list', () => {
    expect(acpSessionList({})).toEqual([]);
  });
});

describe('latest', () => {
  const deferred = <T,>() => {
    let resolve!: (v: T) => void;
    let reject!: (e: Error) => void;
    const promise = new Promise<T>((res, rej) => ((resolve = res), (reject = rej)));
    return { promise, resolve, reject };
  };

  it('waits for the first result, then answers with the last one while refreshing once', async () => {
    const entry: Latest<number> = {};
    const fetch = vi.fn<() => Promise<number>>();
    const first = deferred<number>();
    fetch.mockReturnValueOnce(first.promise);
    const a = latest(entry, fetch);
    const b = latest(entry, fetch);
    first.resolve(1);
    expect([await a, await b]).toEqual([1, 1]);
    expect(fetch).toHaveBeenCalledTimes(1);

    const second = deferred<number>();
    fetch.mockReturnValueOnce(second.promise);
    expect(await latest(entry, fetch)).toBe(1);
    expect(await latest(entry, fetch)).toBe(1);
    expect(fetch).toHaveBeenCalledTimes(2);
    second.resolve(2);
    await second.promise;
    await Promise.resolve();
    expect(entry.current).toBe(2);
  });

  it('keeps the last result when a refresh fails', async () => {
    const entry: Latest<number> = { current: 1 };
    const failed = deferred<number>();
    expect(await latest(entry, () => failed.promise)).toBe(1);
    failed.reject(new Error('agent exited'));
    await failed.promise.catch(() => {});
    await Promise.resolve();
    expect(entry.current).toBe(1);
    expect(entry.pending).toBeUndefined();
  });

  it('passes the error on when there is nothing to fall back to', async () => {
    await expect(latest({}, () => Promise.reject(new Error('agent exited')))).rejects.toThrow('agent exited');
  });
});
