import { i18n, msgText } from './i18n';
import type { AgentInfo, AgentProfileView, DirListing, ExistingSession, FileEntry, FileView, Item, Machine, MachineOs, Msg, PendingAnswer, RemoteStatus, Session } from './types';

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  let res: Response;
  try {
    res = await fetch(path, {
      method,
      headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch {
    throw new Error(i18n.global.t('error.unreachable'));
  }
  if (res.status === 204) return undefined as T;
  const data = await res.json().catch(() => ({}));
  if (!res.ok) {
    const error = (data as { error?: Msg }).error;
    throw new Error(error ? msgText(error) : i18n.global.t('error.status', { status: res.status }));
  }
  return data as T;
}

const m = (machineId: string) => `/api/machines/${encodeURIComponent(machineId)}`;
const s = (sessionId: string) => `/api/sessions/${encodeURIComponent(sessionId)}`;

export const api = {
  machines: () => call<Machine[]>('GET', '/api/machines'),
  addMachine: (input: { target: string; port: string; name: string; os: MachineOs | null }) => call<Machine>('POST', '/api/machines', input),
  removeMachine: (machineId: string) => call<void>('DELETE', m(machineId)),
  remoteStatus: (machineId: string) => call<RemoteStatus>('POST', `${m(machineId)}/remote/check`),
  installRemote: (machineId: string) => call<RemoteStatus>('POST', `${m(machineId)}/remote/install`),
  startRemote: (machineId: string) => call<RemoteStatus>('POST', `${m(machineId)}/remote/start`),
  allProfiles: () => call<AgentProfileView[]>('GET', '/api/profiles'),
  agents: (machineId: string) => call<AgentInfo[]>('GET', `${m(machineId)}/agents`),
  dirs: (machineId: string, path?: string) =>
    call<DirListing>('GET', `${m(machineId)}/dirs${path ? `?path=${encodeURIComponent(path)}` : ''}`),
  addProfile: (machineId: string, p: { name: string; kind: string; configDir: string }) =>
    call<AgentProfileView>('POST', `${m(machineId)}/profiles`, p),
  updateProfile: (machineId: string, id: string, patch: { name?: string; defaultModel?: string | null }) =>
    call<AgentProfileView>('PATCH', `${m(machineId)}/profiles/${id}`, patch),
  removeProfile: (machineId: string, id: string) => call<void>('DELETE', `${m(machineId)}/profiles/${id}`),

  sessions: () => call<Session[]>('GET', '/api/sessions'),
  createSession: (profileId: string, cwd: string, agentSessionId?: string) =>
    call<Session>('POST', '/api/sessions', { profileId, cwd, agentSessionId }),
  existingSessions: (profileId: string, cwd: string) =>
    call<ExistingSession[]>('GET', `/api/profiles/${encodeURIComponent(profileId)}/existing-sessions?cwd=${encodeURIComponent(cwd)}`),
  items: (id: string) => call<Item[]>('GET', `${s(id)}/items`),
  send: (id: string, text: string) => call<void>('POST', `${s(id)}/messages`, { text }),
  answer: (id: string, pendingId: string, answer: PendingAnswer) => call<void>('POST', `${s(id)}/answer`, { pendingId, answer }),
  cancel: (id: string) => call<void>('POST', `${s(id)}/cancel`),
  update: (id: string, patch: { model?: string; mode?: string; name?: string | null }) => call<Session>('PATCH', s(id), patch),
  resume: (id: string) => call<Session>('POST', `${s(id)}/resume`),
  removeSession: (id: string) => call<void>('DELETE', s(id)),

  files: (machineId: string, path: string) => call<FileEntry[]>('GET', `${m(machineId)}/files?path=${encodeURIComponent(path)}`),
  file: (machineId: string, path: string) => call<FileView>('GET', `${m(machineId)}/file?path=${encodeURIComponent(path)}`),
  /** For <img src>; v changes the URL when the file changes */
  rawUrl: (machineId: string, path: string, v?: number) => `${m(machineId)}/raw?path=${encodeURIComponent(path)}${v ? `&v=${v}` : ''}`,
};
