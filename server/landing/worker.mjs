import page from './index.html';
import cover from './cover.svg';
import poster from './groova-poster.webp';
import icon from '../../assets/icon/groova.svg';
import badge from '../../site/badge/classic.png';
import inter from './inter.woff2';
import license from './OFL.txt';
import { findRelease, render } from './releases.mjs';
import { languageFor, languages } from './languages.mjs';
import { videoResponse } from './video.mjs';

const files = new Map([
  ['/music/cover.svg', [cover, 'image/svg+xml']],
  ['/music/groova-poster.webp', [poster, 'image/webp']],
  ['/music/groova.svg', [icon, 'image/svg+xml']],
  ['/music/classic.png', [badge, 'image/png']],
  ['/music/inter.woff2', [inter, 'font/woff2']],
  ['/music/OFL.txt', [license, 'text/plain; charset=utf-8']],
]);

const headers = {
  'Content-Security-Policy': "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; img-src 'self' data:; media-src 'self'; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
  'X-Content-Type-Options': 'nosniff',
  'Referrer-Policy': 'no-referrer',
};

// Keep the last complete release through temporary GitHub outages. Never cache room traffic.
async function downloads(url, ctx) {
  const key = new URL('/music/release-cache-v1', url).href;
  const cache = caches.default;
  const cached = await cache.match(key);
  const previous = cached && await cached.json();
  if (previous && previous.refresh > Date.now()) return previous.release;

  const refresh = async () => {
    let release;
    try {
      const response = await fetch('https://api.github.com/repos/korefs/Groova/releases?per_page=30', {
        headers: { 'User-Agent': 'Groova', Accept: 'application/vnd.github+json' },
        signal: AbortSignal.timeout(3500),
      });
      if (response.ok) release = findRelease(await response.json());
    } catch { /* Use the cached release or the repository page. */ }
    const entry = { release: release || previous?.release || null, refresh: Date.now() + (release ? 300000 : 60000) };
    ctx.waitUntil(cache.put(key, Response.json(entry, { headers: { 'Cache-Control': 'public, max-age=86400' } })));
    return entry.release;
  };
  if (previous?.release) {
    ctx.waitUntil(refresh());
    return previous.release;
  }
  return refresh();
}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    const head = request.method === 'HEAD';
    if (!head && request.method !== 'GET') return new Response(null, { status: 405, headers: { Allow: 'GET, HEAD' } });
    if (url.pathname.startsWith('/music/') && url.pathname.endsWith('.mp4')) {
      return videoResponse(request, await env.ASSETS.fetch(request));
    }
    if (files.has(url.pathname)) {
      const [asset, type] = files.get(url.pathname);
      return new Response(head ? null : asset, { headers: { ...headers, 'Content-Type': type, 'Cache-Control': 'public, max-age=86400' } });
    }
    const language = languageFor(url.pathname, request.headers.get('Accept-Language'));
    if (!language) return new Response(null, { status: 404 });
    const release = await downloads(url, ctx).catch(() => null);
    const cache = url.pathname === '/' ? { Vary: 'Accept-Language', 'Cache-Control': 'private, max-age=60' } : { 'Cache-Control': 'public, max-age=60' };
    return new Response(head ? null : render(page, release, language, url.pathname === '/'), {
      headers: { ...headers, ...cache, 'Content-Type': 'text/html; charset=utf-8', 'Content-Language': languages[language].locale },
    });
  },
};
