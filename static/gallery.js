(() => {
  const box = document.querySelector(".product-photos");
  const main = box.querySelector(".photo-main");
  const thumbs = [...box.querySelectorAll(".photo-strip a")];
  const dialog = box.querySelector("dialog");
  let index = 0;

  function show(n) {
    index = (n + thumbs.length) % thumbs.length;
    const link = thumbs[index];
    main.href = link.href;
    main.querySelector("img").src = link.href;
    dialog.querySelector("img").src = link.href;
    for (const [i, thumb] of thumbs.entries()) thumb.setAttribute("aria-current", String(i === index));
    for (const count of box.querySelectorAll(".photo-count")) count.textContent = (index + 1) + " / " + thumbs.length;
    if (thumbs.length > 1) {
      const strip = link.parentElement;
      strip.scrollLeft = link.offsetLeft - (strip.clientWidth - link.offsetWidth) / 2;
    }
  }

  function enlarge(event, n) {
    if (event.ctrlKey || event.metaKey || event.shiftKey) return;
    event.preventDefault();
    show(n);
    dialog.showModal();
  }
  thumbs.forEach((thumb, n) => thumb.addEventListener("click", event => {
    event.preventDefault();
    show(n);
  }));
  main.addEventListener("click", event => enlarge(event, index));
  for (const image of document.querySelectorAll(".markdown-body img")) {
    const n = thumbs.findIndex(link => link.href === image.src);
    if (n < 0) continue;
    const link = document.createElement("a");
    link.href = image.src;
    link.setAttribute("aria-label", "放大查看图片");
    image.replaceWith(link);
    link.append(image);
    link.addEventListener("click", event => enlarge(event, n));
  }
  dialog.querySelector(".photo-close").onclick = () => dialog.close();
  dialog.addEventListener("click", event => { if (event.target === dialog) dialog.close(); });
  dialog.querySelector(".photo-prev").onclick = () => show(index - 1);
  dialog.querySelector(".photo-next").onclick = () => show(index + 1);
  box.addEventListener("keydown", event => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    show(index + (event.key === "ArrowLeft" ? -1 : 1));
    if (thumbs.includes(event.target)) thumbs[index].focus({preventScroll:true});
  });
  for (const area of [main, dialog]) {
    let start;
    area.addEventListener("touchstart", event => {
      start = event.touches.length === 1 ? event.touches[0] : null;
    }, {passive:true});
    area.addEventListener("touchend", event => {
      if (!start) return;
      const dx = event.changedTouches[0].clientX - start.clientX;
      const dy = event.changedTouches[0].clientY - start.clientY;
      if (Math.abs(dx) > Math.max(45, Math.abs(dy))) {
        event.preventDefault();
        show(index + (dx < 0 ? 1 : -1));
      }
      start = null;
    }, {passive:false});
  }
  box.querySelector(".photo-strip").hidden = thumbs.length === 1;
  main.querySelector(".photo-count").hidden = thumbs.length === 1;
  if (thumbs.length === 1) box.classList.add("single");
  show(0);
})();
