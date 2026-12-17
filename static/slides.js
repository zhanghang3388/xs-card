(() => {
  const root = document.querySelector('.carousel');
  const items = [...root.querySelectorAll('.banner')];
  const controls = root.querySelector('.slide-controls');
  const buttons = [...controls.querySelectorAll('button[aria-pressed]')];
  const pause = controls.querySelector('.pause');
  let current = 0;
  let paused = matchMedia('(prefers-reduced-motion: reduce)').matches;
  function select(index) {
    current = index;
    items.forEach((item, i) => {
      item.hidden = index !== i;
      buttons[i].setAttribute('aria-pressed', String(index === i));
    });
  }
  function update() {
    pause.setAttribute('aria-label', paused ? '播放轮播' : '暂停轮播');
    pause.textContent = paused ? '▶' : 'Ⅱ';
  }
  buttons.forEach((btn, i) => btn.addEventListener('click', () => select(i)));
  pause.addEventListener('click', () => { paused = !paused; update(); });
  controls.hidden = false;
  update();
  setInterval(() => {
    if (!paused && !document.hidden && !root.matches(':hover') && !root.querySelector('.banner:focus-within')) {
      select((current + 1) % items.length);
    }
  }, 6500);
})();
