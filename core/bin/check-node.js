// Loaded before the version check passes: keep to syntax very old Node versions can parse
export function tooOld(version) {
  return Number(String(version).split('.')[0]) < 24;
}
