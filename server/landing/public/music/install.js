const dialog = document.querySelector('#install-dialog');
const player = document.querySelector('#install-video');
const screenArea = document.querySelector('.guide-screen');
const progress = document.querySelector('.guide-progress');
const target = document.querySelector('#guide-target');
const play = document.querySelector('#guide-play');
const back = document.querySelector('#guide-back');
const next = document.querySelector('#guide-next');
const language = player.dataset.language;

// Each three-second scene has one clickable region in the 960 × 540 recording.
// Localized button widths vary; the last scene shows Groova open, with no target.
const seconds = 3;
const regions = {
  mac: [
    [300, 176, 125, 129], [447, 176, 117, 129], [300, 176, 117, 129],
    [324, language === 'pt' ? 381 : 370, 312, 36], [25, 7, 17, 20],
    [20, 87, 294, 33], [67, 440, 271, 36],
    { pt: [712, 336, 156, 31], es: [733, 336, 135, 31], en: [709, 330, 117, 31] }[language],
    [324, language === 'pt' ? 336 : 326, 312, 36],
  ],
  windows: [
    [275, 253, 602, 34], [414, 248, 282, 38], [555, 365, 106, 36], [275, 253, 602, 34],
    { pt: [171, 236, 152, 27], es: [171, 236, 142, 27], en: [171, 209, 81, 27] }[language],
    { pt: [406, 380, 223, 43], es: [409, 380, 235, 43], en: [525, 380, 138, 43] }[language],
  ],
};
let platform, steps, current;

function showStep(index) {
  if (index === current) return;
  current = index;
  document.querySelector('#guide-count').textContent = `${index + 1} / ${steps.length}`;
  document.querySelector('#guide-step').textContent = steps[index].textContent;
  back.disabled = index === 0;
  next.disabled = index === steps.length - 1;
  for (const [i, button] of Array.from(progress.children).entries()) {
    button.setAttribute('aria-current', i === index ? 'step' : 'false');
  }
  const region = regions[platform][index];
  target.hidden = !region;
  if (!region) return;
  const [x, y, width, height] = region;
  target.style.left = `${(x + width / 2) / 960 * 100}%`;
  target.style.top = `${(y + height / 2) / 540 * 100}%`;
  target.style.width = `${width / 960 * 100}%`;
  target.style.height = `${height / 540 * 100}%`;
}

function updatePlayback() {
  screenArea.classList.toggle('paused', player.paused);
  const mode = player.ended ? 2 : player.paused ? 0 : 1;
  Array.from(play.children).forEach((label, index) => { label.hidden = index !== mode; });
}

function jump(index) {
  if (index < 0 || index >= steps.length) return;
  player.pause();
  // Stop after the pointer has reached the control, before the simulated click.
  player.currentTime = index * seconds + 2;
  showStep(index);
  updatePlayback();
}

function start() {
  player.play().catch(updatePlayback);
}

player.addEventListener('timeupdate', () => {
  if (dialog.open && !player.seeking) showStep(Math.min(steps.length - 1, Math.floor(player.currentTime / seconds)));
});
for (const event of ['play', 'pause', 'ended']) player.addEventListener(event, updatePlayback);
player.addEventListener('error', () => {
  if (dialog.open) {
    screenArea.hidden = true;
    play.hidden = true;
  }
});
play.addEventListener('click', () => player.paused ? start() : player.pause());
back.addEventListener('click', () => jump(current - 1));
next.addEventListener('click', () => jump(current + 1));
target.addEventListener('click', () => jump(current + 1));

for (const link of document.querySelectorAll('[data-install]')) {
  link.addEventListener('click', event => {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    platform = link.dataset.install;
    steps = Array.from(document.querySelector(`#${platform}-steps`).children);
    document.querySelector('#guide-os').textContent = platform === 'mac' ? 'macOS' : 'Windows';
    document.querySelector('#download-again').href = link.href;
    progress.replaceChildren(...steps.map((step, index) => {
      const button = document.createElement('button');
      button.setAttribute('aria-label', `${index + 1}. ${step.textContent}`);
      button.addEventListener('click', () => jump(index));
      return button;
    }));
    current = -1;
    screenArea.hidden = play.hidden = false;
    player.preload = 'auto';
    player.src = `/music/install-${platform}-${language}.mp4`;
    showStep(0);
    dialog.showModal();
    dialog.scrollTop = 0;
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) jump(0);
    else start();
  });
}

document.querySelector('#install-close').addEventListener('click', () => dialog.close());
dialog.addEventListener('close', () => {
  player.pause();
  player.removeAttribute('src');
  player.load();
});
