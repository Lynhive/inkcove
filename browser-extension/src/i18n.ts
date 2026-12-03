export function t(key: string, fallback: string, substitutions?: string | string[]): string {
  const api = globalThis.chrome?.i18n
  if (api?.getMessage) {
    const localized = api.getMessage(key, substitutions)
    if (localized) return localized
  }
  return fallback
}

export function applyI18n(root: ParentNode = document): void {
  const api = globalThis.chrome?.i18n
  if (!api?.getMessage) return
  if (api.getUILanguage) {
    document.documentElement.lang = api.getUILanguage()
  }
  for (const el of root.querySelectorAll<HTMLElement>('[data-i18n]')) {
    const key = el.dataset.i18n
    if (!key) continue
    const msg = api.getMessage(key)
    if (msg) el.textContent = msg
  }
  for (const el of root.querySelectorAll<HTMLElement>('[data-i18n-placeholder]')) {
    const key = el.dataset.i18nPlaceholder
    if (!key) continue
    const msg = api.getMessage(key)
    if (msg && 'placeholder' in el) (el as HTMLInputElement).placeholder = msg
  }
  for (const el of root.querySelectorAll<HTMLElement>('[data-i18n-title]')) {
    const key = el.dataset.i18nTitle
    if (!key) continue
    const msg = api.getMessage(key)
    if (msg) el.title = msg
  }
}
