(() => {
  const form = document.getElementById("shortcut-form");
  const preview = form.querySelector(".shortcut-preview");
  const strip = preview.querySelector(".shortcuts");
  const rows = Array.from(form.querySelectorAll("[data-target]"), row => ({
    target: row.dataset.target,
    toggle: row.querySelector("input[type=checkbox]"),
    title: row.querySelector("input[maxlength]"),
    icon: row.querySelector("select"),
    graphic: row.querySelector(".shortcut-icon svg, .shortcut-icon img"),
    position: row.querySelector("input[type=number]")
  }));
  function render() {
    for (const row of rows) {
      if (row.icon) row.graphic.querySelector("use").setAttribute("href", "/static/images/icons.svg#" + row.icon.value);
    }
    const active = rows.filter(row => row.toggle.checked).sort((a, b) =>
      Number(a.position.value) - Number(b.position.value) || (a.target < b.target ? -1 : 1)
    );
    preview.querySelector("output").textContent = "已选 " + active.length + " 项";
    preview.querySelector(".empty").hidden = active.length !== 0;
    strip.parentElement.hidden = active.length === 0;
    strip.style.setProperty("--count", active.length);
    strip.replaceChildren(...active.map((row, index) => {
      const card = document.createElement("div");
      card.className = "shortcut";
      card.style.setProperty("--index", index + 1);
      const icon = row.icon ? document.createElement("span") : row.graphic.cloneNode(true);
      if (row.icon) icon.append(row.graphic.cloneNode(true));
      const title = document.createElement("b");
      title.textContent = row.title.value.trim() || row.title.placeholder;
      card.title = title.textContent;
      card.append(icon, title);
      return card;
    }));
  }
  for (const button of form.querySelectorAll("[data-select]")) {
    button.addEventListener("click", () => {
      for (const row of rows) row.toggle.checked = button.dataset.select === "all";
      render();
    });
  }
  const views = preview.querySelectorAll("[data-view]");
  for (const button of views) {
    button.addEventListener("click", () => {
      for (const view of views) view.setAttribute("aria-pressed", String(view === button));
      preview.classList.toggle("phone", button.dataset.view === "phone");
    });
  }
  form.addEventListener("input", render);
  form.addEventListener("reset", () => requestAnimationFrame(render));
  render();
  preview.hidden = false;
  form.querySelector(".shortcut-controls").hidden = false;
})();
