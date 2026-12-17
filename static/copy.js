const feedback = document.querySelector('.copy-feedback');
for (const button of document.querySelectorAll('[data-copy]')) {
  button.hidden = false;
  const target = document.getElementById(button.dataset.copy);
  const original = button.textContent;
  let reset;
  button.addEventListener('click', async () => {
    clearTimeout(reset);
    try {
      await navigator.clipboard.writeText(target.textContent);
      button.textContent = '已复制';
      feedback.textContent = `${original.slice(2)}已复制`;
    } catch {
      const range = document.createRange();
      range.selectNodeContents(target);
      const selection = window.getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      feedback.textContent = '已选中文字，请手动复制。';
    }
    reset = setTimeout(() => {
      button.textContent = original;
      feedback.textContent = '';
    }, 2000);
  });
}
