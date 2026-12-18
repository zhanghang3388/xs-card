(() => {
  const box = document.querySelector(".product-gallery");
  const limit = Number(box.dataset.limit);
  const grid = box.querySelector(".gallery-grid");
  const add = grid.querySelector(".gallery-add");
  const input = add.querySelector("input");
  const form = input.form;
  const text = form.elements.rich_text;
  const alert = box.querySelector(".error");
  const photos = Array.from(grid.querySelectorAll(".gallery-card"), card => ({
    number: Number(card.dataset.number),
    revision: card.dataset.revision,
    src: card.querySelector("img").getAttribute("src")
  }));
  const base = photos.map(p => p.revision).join(",");
  let next = Math.max(0, ...photos.map(p => p.number)) + 1;
  let dragging = null;
  let reading = false;

  function message(value) {
    alert.textContent = value;
    alert.hidden = !value;
    if (value && document.querySelector(".md-editor.expanded")) {
      document.querySelector(".md-status").textContent = value;
    } else if (value) alert.scrollIntoView({block:"nearest"});
  }

  function move(from, to) {
    if (to < 0 || to >= photos.length || from === to) return;
    photos.splice(to, 0, photos.splice(from, 1)[0]);
    render();
  }

  function remove(photo) {
    const pattern = new RegExp("!\\[[^\\]\\n]*\\]\\(图" + photo.number + "\\)", "g");
    if (pattern.test(text.value)) {
      if (!confirm("这张图已插入正文。移除图片并同时删除正文中的引用？")) return;
      text.value = text.value.replace(pattern, "");
    }
    photos.splice(photos.indexOf(photo), 1);
    if (photo.file) URL.revokeObjectURL(photo.src);
    message("");
    render();
    text.dispatchEvent(new Event("input"));
  }

  function insert(items) {
    const markup = items.map(p => "![图" + p.number + "](图" + p.number + ")").join("\n\n");
    text.dispatchEvent(new CustomEvent("insert-markdown", {detail: markup}));
  }

  function render() {
    grid.querySelectorAll(".gallery-card").forEach(card => card.remove());
    photos.forEach((photo, i) => {
      const card = document.createElement("div");
      card.className = "gallery-card";
      card.dataset.number = photo.number;
      card.draggable = true;
      card.innerHTML = '<img draggable="false"><span></span><button type="button" class="gallery-remove" title="移除图片">×</button>' +
        '<div><button type="button" title="向左移动">‹</button><button type="button">插入正文</button><button type="button" title="向右移动">›</button></div>';
      const label = "图" + photo.number;
      const image = card.querySelector("img");
      image.src = photo.src;
      image.alt = label;
      card.querySelector("span").textContent = label;
      const [del, left, inline, right] = card.querySelectorAll("button");
      del.setAttribute("aria-label", "移除" + label);
      del.onclick = () => remove(photo);
      left.disabled = i === 0;
      right.disabled = i === photos.length - 1;
      left.onclick = () => move(i, i - 1);
      right.onclick = () => move(i, i + 1);
      inline.onclick = () => insert([photo]);
      card.ondragstart = event => {
        dragging = i;
        event.dataTransfer.setData("text/plain", label);
        event.dataTransfer.effectAllowed = "move";
      };
      card.ondragend = () => {
        dragging = null;
        grid.classList.remove("drag-over");
      };
      card.ondrop = event => {
        if (dragging === null) return;
        event.preventDefault();
        move(dragging, i);
        dragging = null;
      };
      grid.insertBefore(card, add);
    });
    box.querySelector(".gallery-count").textContent = photos.length + " / " + limit;
    add.hidden = photos.length >= limit;
  }

  async function loadFiles(files, inline) {
    if (!files.length || reading) return;
    message("");
    if (files.length + photos.length > limit) return message("最多添加 " + limit + " 张展示图，请减少所选图片。");
    reading = true;
    const batch = [];
    try {
      for (const file of files) {
        if (file.type && !input.accept.split(",").includes(file.type)) throw Error("请选择 PNG、JPG 或 WebP 图片。");
        if (file.size > 5 * 1024 * 1024) throw Error(file.name + " 超过 5 MiB，请压缩后再上传。");
        const src = URL.createObjectURL(file);
        batch.push({number: next + batch.length, file, src});
        const img = new Image();
        img.src = src;
        try { await img.decode(); } catch { throw Error("无法读取图片 " + file.name); }
        if (Math.max(img.naturalWidth, img.naturalHeight) > 5000) throw Error("图片宽高不能超过 5000 像素。");
      }
    } catch (error) {
      batch.forEach(photo => URL.revokeObjectURL(photo.src));
      return message(error.message);
    } finally { reading = false; }
    next += batch.length;
    photos.push(...batch);
    render();
    if (inline) insert(batch);
    else text.dispatchEvent(new Event("input"));
  }

  // Retain original files locally until the product and its images can be saved together.
  function productData() {
    const data = new FormData(form);
    data.delete("gallery");
    data.set("gallery_order", photos.map(p => p.number).join(","));
    data.set("gallery_base", base);
    for (const photo of photos) if (photo.file) data.append("gallery", photo.file);
    return data;
  }
  const status = document.createElement("span");
  status.setAttribute("role", "status");
  form.querySelector(".actions").append(status);
  form.addEventListener("submit", async event => {
    event.preventDefault();
    const save = form.querySelector(".actions .primary");
    if (reading || save.disabled) {
      status.textContent = reading ? "正在读取图片，请稍后保存。" : "正在保存…";
      return;
    }
    save.disabled = true;
    status.className = "muted";
    status.textContent = "正在保存…";
    try {
      const result = await fetch(form.action, {method: "POST", body: productData()});
      if (result.redirected && result.url.includes("/admin/login")) throw Error("登录已过期，请在新窗口重新登录后保存。");
      if (result.redirected) {
        location.assign(result.url);
        return;
      }
      throw Error(await result.text());
    } catch (error) {
      status.className = "error";
      status.textContent = error.message || "保存失败，请重试。";
      save.disabled = false;
    }
  });

  input.addEventListener("change", () => {
    loadFiles([...input.files], false);
    input.value = "";
  });
  for (const area of [grid, text]) {
    area.addEventListener("dragover", event => {
      if (area === grid || event.dataTransfer.types.includes("Files")) {
        event.preventDefault();
        area.classList.add("drag-over");
      }
    });
    area.addEventListener("dragleave", () => area.classList.remove("drag-over"));
    area.addEventListener("drop", event => {
      area.classList.remove("drag-over");
      if (dragging !== null && area === text) {
        event.preventDefault();
        insert([photos[dragging]]);
        dragging = null;
      } else if (event.dataTransfer.files.length) {
        event.preventDefault();
        loadFiles([...event.dataTransfer.files], area === text);
      }
    });
  }
  text.addEventListener("paste", event => {
    if (!event.clipboardData.files.length) return;
    event.preventDefault();
    loadFiles([...event.clipboardData.files], true);
  });
  const picker = document.createElement("input");
  picker.type = "file";
  picker.multiple = true;
  picker.accept = input.accept;
  picker.onchange = () => {
    loadFiles([...picker.files], true);
    picker.value = "";
  };

  function choose() {
    if (!photos.length) return picker.click();
    const dialog = document.createElement("dialog");
    dialog.className = "image-picker";
    dialog.setAttribute("aria-label", "插入商品图片");
    dialog.innerHTML = '<div class="bar"><h2>插入商品图片</h2><button class="text" type="button" aria-label="关闭">×</button></div>' +
      '<div class="image-choices"></div><button type="button" class="primary">上传新图片</button>';
    dialog.querySelector(".text").onclick = () => dialog.close();
    const upload = dialog.querySelector(".primary");
    if (photos.length >= limit) upload.remove();
    upload.onclick = () => {
      dialog.close();
      picker.click();
    };
    const choices = dialog.querySelector(".image-choices");
    for (const photo of photos) {
      const choice = document.createElement("button");
      choice.type = "button";
      const image = new Image();
      image.src = photo.src;
      image.alt = "";
      choice.append(image, "图" + photo.number);
      choice.onclick = () => {
        dialog.close();
        insert([photo]);
      };
      choices.append(choice);
    }
    dialog.onclose = () => dialog.remove();
    document.body.append(dialog);
    dialog.showModal();
  }
  window.productImages = {
    url: number => photos.find(photo => photo.number === number)?.src,
    choose
  };
  render();
})();
