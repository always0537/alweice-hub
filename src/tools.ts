import type { IconName } from './components/icons';
import { i18n } from './i18n';

/** Claude Code tools (no ACP kind): verb key and the input field that names the target */
const claudeTools: Record<string, [verb: string, targetField: string]> = {
  Bash: ['execute', 'command'],
  PowerShell: ['execute', 'command'],
  Read: ['read', 'file_path'],
  Edit: ['edit', 'file_path'],
  Write: ['write', 'file_path'],
  Grep: ['search', 'pattern'],
  Glob: ['search', 'pattern'],
  WebFetch: ['fetch', 'url'],
  WebSearch: ['webSearch', 'query'],
  Skill: ['skill', 'skill'],
  Agent: ['agent', 'description'],
  NotebookEdit: ['edit', 'notebook_path'],
  TaskGet: ['todos', 'taskId'],
  TaskList: ['todos', ''],
};

const verbKey = (tool: { name: string; toolKind?: string }) => tool.toolKind ?? claudeTools[tool.name]?.[0];

export function toolVerb(tool: { name: string; toolKind?: string }): string {
  const { t, te } = i18n.global;
  const key = verbKey(tool);
  return key && te(`tool.verb.${key}`) ? t(`tool.verb.${key}`) : tool.name;
}

const icons: Record<string, IconName> = {
  read: 'file',
  edit: 'pencil',
  write: 'pencil',
  delete: 'close',
  move: 'files',
  search: 'search',
  execute: 'terminal',
  fetch: 'globe',
  webSearch: 'globe',
  todos: 'list',
  think: 'info',
};

export function toolIcon(tool: { name: string; toolKind?: string }): IconName {
  return icons[verbKey(tool) ?? ''] ?? 'bolt';
}

export function toolTarget(tool: { name: string; title?: string; input?: Record<string, unknown> }): string {
  if (tool.title) return tool.title;
  const field = claudeTools[tool.name]?.[1];
  const v = field ? tool.input?.[field] : undefined;
  return typeof v === 'string' ? v : '';
}
