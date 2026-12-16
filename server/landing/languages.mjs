// The explicit language URLs are shareable and work without cookies or client scripts.
export const languages = {
  pt: {
    locale: 'pt-BR', language: 'Idioma', links: 'Links',
    socialAlt: 'Groova, player de YouTube Music para computador. Um gato preto com fones rosa sobre fundo verde-limão.',
    title: 'Ouça junto no YouTube Music', play: 'Dê o play.', together: 'Ouça junto.',
    lead: 'Crie uma sala, monte a fila com seus amigos e ouça o YouTube Music em sincronia.',
    watch: 'Ver vídeo', video: 'Groova em ação', videoLanguage: 'Vídeo em inglês',
    videoSummary: 'Veja como convidar amigos, organizar a fila e escolher quem controla a música.',
    download: 'Baixe o app', platforms: 'Baixe o Groova para Windows e macOS.',
    releases: 'Todas as versões', fallback: 'Versões no GitHub', verify: 'Verificar SHA-256',
    portable: 'Versões portáteis, sem assinatura de desenvolvedor.',
    footer: 'Cliente independente do YouTube Music', source: 'Código-fonte',
    help: 'Como funciona?', close: 'Fechar',
    install: 'Baixe o ZIP para o seu computador, extraia a pasta e abra o Groova. Cada pessoa usa a própria conta do YouTube Music.',
    invite: 'Em <strong>Ouvir juntos</strong>, crie uma sala e envie o código para seus amigos. Todos precisam usar o mesmo servidor.',
    control: 'Escolha uma música e dê o play. Você decide quem pode editar a fila e controlar a reprodução.',
  },
  es: {
    locale: 'es', language: 'Idioma', links: 'Enlaces',
    socialAlt: 'Groova, reproductor de escritorio para YouTube Music. Un gato negro con auriculares rosas sobre un fondo verde lima.',
    title: 'Escucha YouTube Music con tus amigos', play: 'Tu música.', together: 'En compañía.',
    lead: 'Crea una sala, arma la cola con tus amigos y escucha YouTube Music en sincronía.',
    watch: 'Ver video', video: 'Groova en acción', videoLanguage: 'Video en inglés',
    videoSummary: 'Descubre cómo invitar a tus amigos, organizar la cola y elegir quién controla la música.',
    download: 'Descarga la app', platforms: 'Descarga Groova para Windows y macOS.',
    releases: 'Todas las versiones', fallback: 'Versiones en GitHub', verify: 'Verificar SHA-256',
    portable: 'Versiones portátiles sin firma de desarrollador.',
    footer: 'Cliente independiente de YouTube Music', source: 'Código fuente',
    help: '¿Cómo funciona?', close: 'Cerrar',
    install: 'Descarga el ZIP para tu computadora, extrae la carpeta y abre Groova. Cada persona usa su propia cuenta de YouTube Music.',
    invite: 'En <strong>Escuchar juntos</strong>, crea una sala y comparte el código con tus amigos. Todos deben usar el mismo servidor.',
    control: 'Elige una canción y dale al play. Tú decides quién puede editar la cola y controlar la reproducción.',
  },
  en: {
    locale: 'en-US', language: 'Language', links: 'Links',
    socialAlt: 'Groova, a desktop player for YouTube Music. A black cat wearing pink headphones on a lime green background.',
    title: 'Listen together on YouTube Music', play: 'Hit play.', together: 'In sync.',
    lead: 'Start a room, build a queue with friends, and listen to YouTube Music together in real time.',
    watch: 'Watch video', video: 'Groova in action', videoLanguage: 'Video in English',
    videoSummary: 'See how to invite friends, organize the queue, and choose who controls the music.',
    download: 'Get the app', platforms: 'Download Groova for Windows and macOS.',
    releases: 'All releases', fallback: 'GitHub releases', verify: 'Verify SHA-256',
    portable: 'Portable builds without a developer signature.',
    footer: 'Independent YouTube Music client', source: 'Source code',
    help: 'How it works', close: 'Close',
    install: 'Download the ZIP for your computer, extract the folder, and open Groova. Everyone uses their own YouTube Music account.',
    invite: 'Under <strong>Listen together</strong>, start a room and send the code to your friends. Everyone needs to use the same server.',
    control: 'Pick a song and hit play. You decide who can edit the queue and control playback.',
  },
};

export function languageFor(path, accept = '') {
  if (path !== '/') return /^\/(pt|es|en)\/?$/.exec(path)?.[1] ?? null;
  let best = 'pt', priority = 0;
  for (const range of (accept || '').toLowerCase().split(',')) {
    const [tag, weight] = range.trim().split(/\s*;\s*q=/);
    const code = tag.split('-')[0];
    const q = weight === undefined ? 1 : Number(weight);
    if (Object.hasOwn(languages, code) && q > priority && q <= 1) {
      best = code;
      priority = q;
    }
  }
  return best;
}
