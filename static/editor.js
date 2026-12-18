(() => {
  const input = document.getElementById("markdown");
  const field = input.parentElement;
  const images = window.productImages;
  const editor = document.createElement("div");
  editor.className = "md-editor";
  editor.innerHTML =
    '<div class="md-bar"><div class="md-tools" role="group" aria-label="排版工具"></div>' +
    '<div class="md-modes" role="group" aria-label="编辑视图"></div></div>' +
    '<div class="md-panes"><div class="md-preview markdown-body" aria-label="实时预览" tabindex="0"></div></div>' +
    '<div class="md-bottom"><span>Markdown</span><span class="md-status" role="status"></span><span class="md-length"></span></div>';
  field.append(editor);
  const bar = editor.querySelector(".md-tools");
  const modes = editor.querySelector(".md-modes");
  const preview = editor.querySelector(".md-preview");
  const status = editor.querySelector(".md-status");
  const length = editor.querySelector(".md-length");
  const compact = window.matchMedia("(max-width: 760px)");
  preview.before(input);
  let mode;
  let request;
  let timer;

  function button(parent, label, title, action) {
    const b = document.createElement("button");
    b.type = "button";
    b.title = title;
    b.setAttribute("aria-label", title.split("（")[0]);
    b.innerHTML = label;
    b.addEventListener("mousedown", e => e.preventDefault());
    b.addEventListener("click", action);
    parent.append(b);
    return b;
  }

  function showMode(value) {
    mode = value;
    editor.dataset.mode = mode;
    for (const b of modes.querySelectorAll("[data-mode]")) {
      b.setAttribute("aria-pressed", String(b.dataset.mode === mode));
    }
    preview.hidden = mode === "edit";
    input.hidden = mode === "preview";
    update(0);
  }

  async function render() {
    request = new AbortController();
    try {
      const result = await fetch("/admin/markdown/preview", {
        method:"POST", body: input.value, signal:request.signal
      });
      if (!result.ok || result.redirected) throw Error();
      const template = document.createElement("template");
      template.innerHTML = await result.text();
      for (const img of template.content.querySelectorAll("img")) {
        const src = images?.url(Number(img.getAttribute("src").slice(6)));
        if (src) img.src = src;
        else img.replaceWith(img.alt);
      }
      preview.replaceChildren(template.content);
      status.textContent = "";
    } catch (error) {
      if (error.name !== "AbortError") status.textContent = "预览暂时不可用，请检查登录状态或网络。";
    }
  }

  function update(delay = 200) {
    length.textContent = input.value.length + " / " + input.maxLength;
    clearTimeout(timer);
    request?.abort();
    status.textContent = "";
    if (!input.value.trim()) preview.replaceChildren();
    else if (!preview.hidden) timer = setTimeout(render, delay);
  }

  function replace(start, end, value, offset = value.length, selected = 0) {
    if (input.value.length + value.length - (end-start) > input.maxLength) {
      status.textContent = "已达到字数限制";
      return;
    }
    if (mode === "preview") showMode(compact.matches ? "edit" : "split");
    input.focus();
    input.setSelectionRange(start, end);
    // Keep browser undo and redo for toolbar edits where the native command is supported.
    if (!document.execCommand?.("insertText", false, value)) input.setRangeText(value, start, end, "end");
    input.setSelectionRange(start + offset, start + offset + selected);
    update(0);
  }
  function wrap(mark, hint) {
    const {value,selectionStart:a,selectionEnd:b} = input;
    const body = value.slice(a, b) || hint;
    if (a >= mark.length && value.slice(a-mark.length,a) === mark && value.slice(b,b+mark.length) === mark) {
      replace(a-mark.length, b+mark.length, body, 0, body.length);
    } else replace(a, b, mark + body + mark, mark.length, body.length);
  }
  function lines(prefix, hint) {
    const {value,selectionStart:a,selectionEnd:b} = input;
    const start = value.lastIndexOf("\n", a - 1) + 1;
    const last = value.indexOf("\n", Math.max(b-1, a));
    const end = last < 0 ? value.length : last;
    const rows = (value.slice(start, end) || hint).split("\n");
    const at = i => prefix === "1. " ? (i + 1) + ". " : prefix;
    const undo = rows.every((row,i) => row.startsWith(at(i)));
    const block = rows.map((row,i) => undo ? row.slice(at(i).length) : at(i) + row.replace(/^(#{1,6} |[-*+] |\d+\. |> )/, "")).join("\n");
    const offset = !undo && rows.length === 1 ? at(0).length : 0;
    replace(start, end, block, offset, block.length - offset);
  }
  function block(markup) {
    const {value,selectionStart:a,selectionEnd:b} = input;
    const before = value.slice(0, a);
    const leading = !before || before.endsWith("\n\n") ? "" : before.endsWith("\n") ? "\n" : "\n\n";
    const trailing = value.slice(b).startsWith("\n\n") ? "" : "\n\n";
    replace(a, b, leading + markup + trailing);
  }
  const commands = [
    ["<b>H</b> 标题", "小标题", () => lines("## ", "小标题")],
    ["<b>B</b> 加粗", "加粗（Ctrl+B）", () => wrap("**", "加粗文字")],
    ["<i>I</i> 斜体", "斜体（Ctrl+I）", () => wrap("*", "斜体文字")],
    ["<s>S</s>", "删除线", () => wrap("~~", "文字")],
    ["<b>•</b> 列表", "无序列表", () => lines("- ", "列表内容")],
    ["<b>1.</b> 编号", "有序列表", () => lines("1. ", "步骤内容")],
    ["<b>❝</b> 引用", "引用", () => lines("> ", "引用内容")],
    ["表格", "插入表格", () => block("| 项目 | 说明 |\n| --- | --- |\n| 名称 | 内容 |")],
    ["分隔线", "插入分隔线", () => block("---")]
  ];
  for (const [label,title,action] of commands) button(bar,label,title,action);
  if (images) {
    button(bar,'<svg aria-hidden="true"><use href="/static/images/icons.svg#image"/></svg> 图片',
      "上传并插入图片", images.choose).className = "md-image";
  }
  for (const [view,label] of [["edit","编辑"],["split","分栏"],["preview","预览"]]) {
    button(modes,label,label,() => showMode(view)).dataset.mode = view;
  }
  const expand = button(modes, "全屏", "全屏编辑", () => {
    const active = editor.classList.toggle("expanded");
    expand.textContent = active ? "退出全屏" : "全屏";
    expand.setAttribute("aria-pressed",String(active));
    (input.hidden ? preview : input).focus({preventScroll:true});
  });
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && editor.classList.contains("expanded") && !document.querySelector("dialog[open]")) expand.click();
  });
  input.addEventListener("input", () => update());
  input.addEventListener("invalid", () => showMode("edit"));
  input.addEventListener("insert-markdown", event => block(event.detail));
  input.addEventListener("keydown", event => {
    if (event.isComposing) return;
    if (event.ctrlKey || event.metaKey) {
      const action = {b:commands[1][2],i:commands[2][2]}[event.key.toLowerCase()];
      if (action) { event.preventDefault(); action(); }
    } else if (event.key === "Enter" && !event.shiftKey && input.selectionStart === input.selectionEnd) {
      const cursor = input.selectionStart;
      const line = input.value.slice(0,cursor).split("\n").pop();
      const match = line.match(/^(\s*)([-*+] |(\d+)\. )(.*)$/);
      if (!match) return;
      event.preventDefault();
      if (!match[4]) replace(cursor-line.length,cursor,"");
      else replace(cursor,cursor,"\n" + match[1] + (match[3] ? (Number(match[3])+1) + ". " : match[2]));
    }
  });
  compact.addEventListener("change", () => showMode(compact.matches ? "edit" : "split"));
  showMode(compact.matches ? "edit" : "split");
})();
