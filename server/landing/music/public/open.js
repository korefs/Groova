const app = document.getElementById('app');
const web = document.getElementById('web');

// A protocol handler doesn't report success. Don't redirect behind the app or a browser prompt.
function openSong() {
  if (document.hidden) return;
  document.removeEventListener('visibilitychange', openSong);
  const timer = setTimeout(() => {
    if (!document.hidden && document.hasFocus()) location.replace(web.href);
  }, 3000);
  function cancel() {
    clearTimeout(timer);
    document.querySelector('h1').hidden = true;
  }
  window.addEventListener('blur', cancel, { once: true });
  window.addEventListener('pagehide', cancel, { once: true });
  document.addEventListener('visibilitychange', cancel, { once: true });
  app.addEventListener('click', cancel, { once: true });
  web.addEventListener('click', cancel, { once: true });
  location.href = app.href;
}

// Background tabs and prerendered pages must not start playback.
if (document.hidden) document.addEventListener('visibilitychange', openSong);
else openSong();
