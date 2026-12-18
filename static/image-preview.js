for (const editor of document.querySelectorAll(".category-upload, .cover-upload")) {
  const file = editor.querySelector('input[type="file"]');
  const isIcon = file.name === "icon";
  const maxBytes = (isIcon ? 1 : 5) * 1024 * 1024;
  const maxSide = isIcon ? 2048 : 5000;
  const clear = editor.querySelector('input[type="checkbox"]');
  const image = editor.querySelector("img");
  const saved = image.getAttribute("src");
  const cancel = document.createElement("button");
  cancel.type = "button";
  cancel.className = "text image-cancel";
  cancel.textContent = "取消选择";
  let preview;

  function show(url) {
    image.hidden = !url;
    if (url) image.src = url;
    else image.removeAttribute("src");
  }

  function refresh() {
    if (preview) URL.revokeObjectURL(preview);
    preview = null;
    file.setCustomValidity("");
    const selected = file.files[0];
    if (!selected) {
      cancel.remove();
      show(clear?.checked ? null : saved);
      return;
    }
    file.closest("label").after(cancel);
    if (clear) clear.checked = false;
    if (selected.size > maxBytes) {
      file.setCustomValidity(isIcon ? "图标不能超过 1 MiB" : "封面不能超过 5 MiB");
    } else if (selected.type && !file.accept.split(",").includes(selected.type)) {
      file.setCustomValidity(isIcon ? "请选择 PNG 图标" : "请选择 PNG、JPG 或 WebP 封面");
    }
    if (!file.validity.valid) {
      show(saved);
      file.reportValidity();
      return;
    }
    preview = URL.createObjectURL(selected);
    show(preview);
  }

  function reject(message) {
    if (!preview || image.src !== preview) return;
    file.setCustomValidity(message);
    show(saved);
    file.reportValidity();
  }
  image.addEventListener("load", () => {
    if (Math.max(image.naturalWidth, image.naturalHeight) > maxSide) reject("图片宽高均不能超过 " + maxSide + " 像素");
  });
  image.addEventListener("error", () => reject("无法读取图片，请重新选择"));
  file.addEventListener("change", refresh);
  cancel.addEventListener("click", () => {
    file.value = "";
    refresh();
    file.focus();
  });
  clear?.addEventListener("change", () => {
    file.value = "";
    refresh();
  });
}
