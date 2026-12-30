// Wrong for a Surface used as a tablet (a phone) and an iPad with a trackpad keyboard (a computer).
const QUERY = '(hover: none) and (pointer: coarse)'

export function touchPrimary(): boolean {
  return window.matchMedia(QUERY).matches
}
