// Wide screens have room for the list of contents.
const contents = document.querySelector('.doc aside details');
if (contents && matchMedia('(min-width: 901px)').matches) contents.open = true;

// A copy button on every block of commands. Without JavaScript, the text can
// still be selected.
if (navigator.clipboard) {
  const { copy, copied } = document.body.dataset;
  for (const pre of document.querySelectorAll('.doc pre')) {
    const box = document.createElement('div');
    box.className = 'code';
    pre.replaceWith(box);
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = copy;
    b.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(pre.innerText);
        b.textContent = copied;
        setTimeout(() => { b.textContent = copy; }, 2000);
      } catch { /* it can be selected */ }
    });
    box.append(pre, b);
  }
}
