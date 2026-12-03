import { describe, expect, it, vi } from 'vitest';
import { localHost } from '../host/local.ts';
import { claudeEnv, listClaudeSessions, messagesToItems, userText } from './claude-session.ts';

const sdk = vi.hoisted(() => ({ listSessions: vi.fn() }));
vi.mock('@anthropic-ai/claude-agent-sdk', async (original) => ({ ...(await original<object>()), listSessions: sdk.listSessions }));

type Msg = Parameters<typeof messagesToItems>[0][number];
const user = (uuid: string, content: unknown, extra: object = {}) => ({ type: 'user', uuid, message: { content }, ...extra }) as unknown as Msg;
const assistant = (content: unknown[], extra: object = {}) => ({ type: 'assistant', uuid: 'a', message: { content }, ...extra }) as unknown as Msg;

describe('messagesToItems', () => {
  it('turns a transcript into user, text and finished tool items', () => {
    const items = messagesToItems([
      user('u1', 'list files'),
      assistant([
        { type: 'text', text: 'Looking.' },
        { type: 'tool_use', id: 't1', name: 'Bash', input: { command: 'ls' } },
      ]),
      user('u2', [{ type: 'tool_result', tool_use_id: 't1', content: 'a.txt' }]),
    ]);
    expect(items).toEqual([
      { kind: 'user', id: 'user-u1', text: 'list files' },
      expect.objectContaining({ kind: 'text', text: 'Looking.' }),
      expect.objectContaining({ kind: 'tool', name: 'Bash', input: { command: 'ls' }, running: false, result: { text: 'a.txt', isError: false } }),
    ]);
  });

  it('stops tools that never got a result and notes the interruption', () => {
    const items = messagesToItems([
      user('u1', 'go'),
      assistant([{ type: 'tool_use', id: 't1', name: 'Bash', input: {} }]),
      user('u2', [{ type: 'text', text: '[Request interrupted by user]' }]),
    ]);
    expect(items[1]).toMatchObject({ kind: 'tool', running: false });
    expect(items[2]).toMatchObject({ kind: 'notice', msg: { key: 'notice.interrupted' } });
  });

  it('shows TodoWrite as a plan instead of a tool', () => {
    const items = messagesToItems([
      user('u1', 'plan it'),
      assistant([
        {
          type: 'tool_use',
          id: 't1',
          name: 'TodoWrite',
          input: {
            todos: [
              { content: 'a', status: 'completed' },
              { content: 'b', status: 'in_progress' },
            ],
          },
        },
      ]),
    ]);
    expect(items.map((i) => i.kind)).toEqual(['user', 'plan']);
    expect(items[1]).toMatchObject({
      entries: [
        { content: 'a', status: 'completed' },
        { content: 'b', status: 'in_progress' },
      ],
    });
  });

  it('builds the plan from TaskCreate results and TaskUpdate calls', () => {
    const items = messagesToItems([
      user('u1', 'go'),
      assistant([{ type: 'tool_use', id: 't1', name: 'TaskCreate', input: { subject: 'write tests' } }]),
      user('u2', [{ type: 'tool_result', tool_use_id: 't1', content: 'Task #7 created' }]),
      assistant([{ type: 'tool_use', id: 't2', name: 'TaskUpdate', input: { taskId: '7', status: 'completed' } }]),
    ]);
    const plans = items.filter((i) => i.kind === 'plan');
    expect(plans).toHaveLength(1);
    expect(plans[0]).toMatchObject({ entries: [{ content: 'write tests', status: 'completed' }] });
  });

  it('leaves subagent messages out', () => {
    const items = messagesToItems([user('u1', 'hi'), assistant([{ type: 'text', text: 'inner' }], { parent_tool_use_id: 'x' })]);
    expect(items).toHaveLength(1);
  });
});

describe('userText', () => {
  it('shows a terminal slash command as typed', () => {
    expect(userText('<command-name>/review</command-name><command-args>42</command-args>')).toEqual({ text: '/review 42' });
  });

  it('drops text Claude Code injects itself', () => {
    expect(userText('<system-reminder>x</system-reminder>')).toBeNull();
    expect(userText('<local-command-stdout>x</local-command-stdout>')).toBeNull();
    expect(userText('   ')).toBeNull();
  });
});

describe("Claude Code's own entries in a transcript", () => {
  const summary = 'This session is being continued from a previous conversation that ran out of context. The summary below covers the earlier portion of the conversation.\n\nSummary:\n1. Work';
  const notification = [
    '<task-notification>',
    '<task-id>b6</task-id>',
    '<status>killed</status>',
    '<summary>Background command "wait for images" was stopped because the system is running low on memory</summary>',
    '<note>Do not start it again.</note>',
    '</task-notification>',
  ].join('\n');

  it('turns a compaction summary into a notice that holds the summary', () => {
    const withReminder = summary.replace('Summary:', '<system-reminder>\n<tools-used-before-summary>Bash</tools-used-before-summary>\n</system-reminder>\nSummary:');
    expect(messagesToItems([user('u1', withReminder)])).toEqual([
      { kind: 'notice', id: expect.any(String), msg: { key: 'notice.compacted' }, detail: summary },
    ]);
  });

  it('turns a background task notification into a one-line notice', () => {
    expect(messagesToItems([user('u1', notification)])).toEqual([
      {
        kind: 'notice',
        id: expect.any(String),
        msg: { key: 'notice.taskEnded', params: { summary: 'Background command "wait for images" was stopped because the system is running low on memory' } },
      },
    ]);
  });

  it('drops a task notification without a summary', () => {
    expect(userText('<task-notification><task-id>x</task-id></task-notification>')).toBeNull();
  });

  it('keeps a message that only mentions these words', () => {
    expect(userText('Why did I get a <task-notification>?')).toEqual({ text: 'Why did I get a <task-notification>?' });
  });
});

describe('claudeEnv', () => {
  it('drops inherited Claude Code variables and sets the Hub ones', () => {
    const env = claudeEnv({ PATH: '/bin', CLAUDECODE: '1', CLAUDE_CODE_SSE_PORT: '9', CLAUDE_CONFIG_DIR: '/old' }, null);
    expect(env).toEqual({ PATH: '/bin', CLAUDE_CODE_ENTRYPOINT: 'local-agent', CLAUDE_CODE_ENABLE_TODO_TOOLS: '1' });
  });

  it('points the agent at the profile config folder', () => {
    expect(claudeEnv({}, '/home/me/.claude-work').CLAUDE_CONFIG_DIR).toBe('/home/me/.claude-work');
  });
});

describe('listClaudeSessions', () => {
  it('prefers the /rename title, sorts newest first and reads the profile folder', async () => {
    let seenDir: string | undefined;
    sdk.listSessions.mockImplementation(async () => {
      seenDir = process.env.CLAUDE_CONFIG_DIR;
      return [
        { sessionId: 'old', summary: 'first prompt', lastModified: 1 },
        { sessionId: 'new', summary: 'auto summary', customTitle: 'Named', lastModified: 2 },
      ];
    });
    const before = process.env.CLAUDE_CONFIG_DIR;
    const list = await listClaudeSessions({ host: localHost, executable: 'claude', cwd: 'D:/proj', configDir: 'D:/cfg' });
    expect(list).toEqual([
      { agentSessionId: 'new', title: 'Named', updatedAt: 2 },
      { agentSessionId: 'old', title: 'first prompt', updatedAt: 1 },
    ]);
    expect(sdk.listSessions).toHaveBeenCalledWith({ dir: 'D:/proj', includeWorktrees: false, includeProgrammatic: false });
    expect(seenDir).toBe('D:/cfg');
    expect(process.env.CLAUDE_CONFIG_DIR).toBe(before);
  });
});
