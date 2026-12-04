/** The environment for programs the core starts: without the variables that make Electron act as Node or mark the desktop launcher */
export function spawnEnv(base: NodeJS.ProcessEnv = process.env): NodeJS.ProcessEnv {
  const env = { ...base };
  delete env.ELECTRON_RUN_AS_NODE;
  delete env.ALWEICE_HUB_LAUNCHER;
  return env;
}
