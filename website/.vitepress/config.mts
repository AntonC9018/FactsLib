import { readdirSync, readFileSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { DefaultTheme, MarkdownRenderer, Plugin } from 'vitepress'
import { withMermaid } from 'vitepress-plugin-mermaid'

const repository = 'https://github.com/AntonC9018/FactsLib'
const website = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const root = dirname(website)

/** Sidebar links to the numbered pages of a folder, named by their first heading. */
function pages(folder: string): DefaultTheme.SidebarItem[] {
  return readdirSync(join(root, folder))
    .filter(file => /^\d+-.*\.md$/.test(file))
    .sort()
    .map(file => {
      const heading = readFileSync(join(root, folder, file), 'utf8').match(/^# (.+)$/m)
      if (!heading) throw new Error(`${folder}/${file} has no heading`)
      return { text: heading[1], link: `/${folder}/${file.replace(/\.md$/, '')}` }
    })
}

/** Points links to files that are not pages, such as facts.h or a folder, at GitHub. */
function linkOtherFilesToGitHub(md: MarkdownRenderer) {
  md.core.ruler.push('other-files', state => {
    const page = state.env.path as string | undefined
    if (!page) return
    for (const token of state.tokens.flatMap(block => block.children ?? [])) {
      const href = token.type === 'link_open' ? token.attrGet('href') : null
      if (!href || !href.startsWith('.') || /\.md(#|$)/.test(href)) continue
      token.attrSet('href', `${repository}/blob/main/${relative(root, resolve(dirname(page), href))}`)
    }
  })
}

/** The pages are outside this folder, so their imports of Vue are looked up from here instead. */
function findVueFromOutside(): Plugin {
  return {
    name: 'find-vue-from-outside',
    enforce: 'pre',
    resolveId(source, importer, options) {
      if (!/^vue(\/|$)/.test(source) || !importer || importer.startsWith(website)) return null
      return this.resolve(source, join(website, 'package.json'), { ...options, skipSelf: true })
    },
  }
}

export default withMermaid({
  title: 'FactsLib',
  description: 'An embeddable engine that keeps results up to date without redoing work.',
  srcDir: '..',
  srcExclude: [
    'README.md',
    'AGENTS.md',
    'tests/**',
    'vendor/**',
    'target/**',
    '.agents/**',
    'website/node_modules/**',
  ],
  rewrites: {
    'website/index.md': 'index.md',
    'docs/guide/README.md': 'docs/guide/index.md',
  },
  cleanUrls: true,
  sitemap: { hostname: 'https://factslib.curmanschii.top' },
  markdown: { config: linkOtherFilesToGitHub },
  vite: { plugins: [findVueFromOutside()] },
  themeConfig: {
    nav: [
      { text: 'Guide', link: '/docs/guide/', activeMatch: '^/docs/guide/' },
      { text: 'Decisions', link: pages('docs/adr')[0].link!, activeMatch: '^/docs/adr/' },
      { text: 'Glossary', link: '/GLOSSARY' },
    ],
    sidebar: {
      '/docs/guide/': [{ text: 'Guide', link: '/docs/guide/', items: pages('docs/guide') }],
      '/docs/adr/': [{ text: 'Decisions', items: pages('docs/adr') }],
    },
    outline: [2, 3],
    search: { provider: 'local' },
    socialLinks: [{ icon: 'github', link: repository }],
    editLink: { pattern: `${repository}/edit/main/:path` },
  },
})
