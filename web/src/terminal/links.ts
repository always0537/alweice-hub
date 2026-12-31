export function openLink(address: string): void {
  let url: URL
  try {
    url = new URL(address)
  } catch {
    return
  }
  if (['http:', 'https:'].includes(url.protocol)) window.open(url.href, '_blank', 'noopener')
}
