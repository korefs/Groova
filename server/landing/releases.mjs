import { languages } from './languages.mjs';

const repo = 'https://github.com/korefs/Groova/releases';
const platforms = ['windows-x64', 'macos-apple-silicon', 'macos-intel'];

// /releases/latest omits prereleases. Pick one published set, never mixed versions.
export function findRelease(releases) {
  const sorted = releases.filter(r => !r.draft && r.published_at)
    .sort((a, b) => Date.parse(b.published_at) - Date.parse(a.published_at));
  for (const { tag_name: tag, assets } of sorted) {
    const current = /^groova-(\d+\.\d+\.\d+)$/.exec(tag);
    const legacy = /^party-(\d+\.\d+\.\d+)-(\d+)$/.exec(tag);
    if (!current && !legacy) continue;
    const version = current ? current[1] : `${legacy[1]}-party.${legacy[2]}`;
    const prefix = current ? 'Groova' : 'groova';
    const ready = name => assets.find(a => a.name === name && a.state === 'uploaded' && a.size > 0);
    const files = {};
    for (const platform of platforms) {
      const file = ready(`${prefix}-${version}-${platform}.zip`);
      if (file) files[platform] = { name: file.name, size: file.size };
    }
    if (platforms.every(key => files[key]) && ready('SHA256SUMS.txt')) return { tag, version, files };
  }
  return null;
}

export function render(html, release, language = 'pt', isRoot = false) {
  const text = languages[language];
  const base = release && `${repo}/download/${release.tag}`;
  const fields = {
    ...text,
    languageCode: language,
    macSteps: text.macSteps.map(step => `<li>${step}</li>`).join(''),
    windowsSteps: text.windowsSteps.map(step => `<li>${step}</li>`).join(''),
    pagePath: isRoot ? '/' : `/${language}/`,
    languageLinks: Object.entries(languages).map(([code, { locale }]) =>
      `<a href="/${code}/" hreflang="${locale}" lang="${locale}" aria-current="${code === language ? 'page' : 'false'}">${code.toUpperCase()}</a>`
    ).join(''),
    version: release ? `v${release.version}` : text.fallback,
    release: release ? `${repo}/tag/${release.tag}` : repo,
    checksums: release ? `${base}/SHA256SUMS.txt` : repo,
  };
  const size = new Intl.NumberFormat(text.locale, { maximumFractionDigits: 1 });
  for (const key of platforms) {
    const file = release?.files[key];
    fields[key] = file ? `${base}/${file.name}` : repo;
    fields[`${key}-size`] = file ? ` · ${size.format(file.size / 1e6)} MB` : '';
    fields[`${key}-guide`] = file ? `data-install="${key.startsWith('macos') ? 'mac' : 'windows'}"` : '';
  }
  return html.replace(/{{([\w-]+)}}/g, (_, key) => fields[key]);
}
