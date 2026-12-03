import { UserError } from '../errors.ts';
import { agy } from './agy.ts';
import { claude } from './claude.ts';
import type { AgentAdapter } from './types.ts';

export const adapters: AgentAdapter[] = [claude, agy];

export function getAdapter(kind: unknown): AgentAdapter {
  const adapter = adapters.find((a) => a.kind === kind);
  if (!adapter) throw new UserError(400, 'error.unknownAgent', { kind: String(kind) });
  return adapter;
}
