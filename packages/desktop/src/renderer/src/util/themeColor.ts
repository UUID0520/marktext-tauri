const themeLoaders = import.meta.glob<string>('../assets/themes/*.theme.css', {
  query: '?inline',
  import: 'default'
})

const prismLoaders = import.meta.glob<string>('../assets/themes/prismjs/*.theme.css', {
  query: '?inline',
  import: 'default'
})

const PRISM_THEME_OVERRIDES: Record<string, string> = {
  'material-dark': 'dark'
}

const themeCache = new Map<string, string>()

export const getCachedThemeCss = (theme: string): string | undefined => themeCache.get(theme)

export const loadThemeCss = async(theme: string): Promise<string | null> => {
  const cached = themeCache.get(theme)
  if (cached !== undefined) return cached

  const themeLoader = themeLoaders[`../assets/themes/${theme}.theme.css`]
  if (!themeLoader) return null

  const prismName = PRISM_THEME_OVERRIDES[theme] ?? theme
  const prismLoader = prismLoaders[`../assets/themes/prismjs/${prismName}.theme.css`]

  const [baseCss, prismCss] = await Promise.all([
    themeLoader(),
    prismLoader ? prismLoader() : Promise.resolve('')
  ])

  const combined = prismCss ? `${baseCss}\n${prismCss}` : baseCss
  themeCache.set(theme, combined)
  return combined
}
