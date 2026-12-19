import { languageFor } from '../languages.mjs';

const labels = {
  pt: { lang: 'pt-BR', opening: 'Abrindo sua música…', app: 'Abrir no Groova', web: 'Continuar no YouTube Music', invalid: 'Link de música inválido' },
  es: { lang: 'es', opening: 'Abriendo tu canción…', app: 'Abrir en Groova', web: 'Continuar en YouTube Music', invalid: 'Enlace de canción no válido' },
  en: { lang: 'en-US', opening: 'Opening your song…', app: 'Open in Groova', web: 'Continue to YouTube Music', invalid: 'Invalid song link' },
};

// Only pass the video ID and an optional start time, never an arbitrary destination or playlist.
function songQuery(params) {
  const ids = params.getAll('v');
  if (ids.length !== 1 || !/^[\w-]{11}$/.test(ids[0])) return null;
  const t = params.get('t');
  const start = t && /^[0-9]{1,10}$/.test(t) && +t > 0 && +t <= 0xffffffff ? `&t=${+t}` : '';
  return `v=${ids[0]}${start}`;
}

function page(text, query, youtube) {
  const title = query ? text.opening : text.invalid;
  return `<!doctype html>
<html lang="${text.lang}">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>${title} · Groova</title>
  <link rel="icon" href="https://groova.cc/music/groova.svg">
  <style>
    body{margin:0;min-height:100svh;display:grid;place-items:center;background:#101012;color:#f9f9f7;font:16px/1.5 system-ui,sans-serif;text-align:center}
    main{padding:24px}img{display:block;margin:auto}strong{font-size:24px;letter-spacing:-.05em}
    h1{font-size:18px;font-weight:400;color:#b6b5bc;margin:12px 0 28px}
    a{display:block;color:inherit;padding:12px 24px;text-underline-offset:4px}
    #app{background:#bdfb61;color:#101012;border-radius:28px;font-weight:700;text-decoration:none;margin-bottom:8px}
    a:focus-visible{outline:2px solid #bdfb61;outline-offset:3px}
  </style>
</head>
<body>
  <main>
    <img src="https://groova.cc/music/groova.svg" width="84" height="84" alt="">
    <strong>Groova</strong>
    <h1>${title}</h1>
    ${query ? `<a id="app" href="groova://watch?${query}">${text.app}</a>
    <a id="web" href="${youtube}">${text.web}</a>
    <script src="/open.js"></script>` : '<a href="https://groova.cc/">groova.cc</a>'}
  </main>
</body>
</html>`;
}

export default {
  fetch(request) {
    const url = new URL(request.url);
    if (!['GET', 'HEAD'].includes(request.method)) return new Response(null, { status: 405, headers: { Allow: 'GET, HEAD' } });
    if (url.pathname === '/') return Response.redirect('https://groova.cc/', 302);
    if (url.pathname !== '/watch') return new Response(null, { status: 404 });

    const query = songQuery(url.searchParams);
    const youtube = `https://music.youtube.com/watch?${query}`;
    const headers = { 'Cache-Control': 'no-store', 'Referrer-Policy': 'no-referrer', 'X-Robots-Tag': 'noindex' };
    if (query && /Android|iPhone|iPad|iPod|Mobile/i.test(request.headers.get('User-Agent'))) {
      return new Response(null, { status: 302, headers: { ...headers, Location: youtube } });
    }
    const text = labels[languageFor('/', request.headers.get('Accept-Language'))];
    return new Response(request.method === 'HEAD' ? null : page(text, query, youtube), {
      status: query ? 200 : 400,
      headers: {
        ...headers,
        'Content-Type': 'text/html; charset=utf-8', 'Content-Language': text.lang,
        'Content-Security-Policy': "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; img-src https://groova.cc; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
      },
    });
  },
};
