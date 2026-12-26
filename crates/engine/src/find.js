// Find in the page: goes to the next place `text` is at, from what is selected on, and selects it, which shows
// it. Answers "which/how many". Nothing of it stays in the page.
(({ text, forward, again, matchCase }) => {
  const fold = c => {
    if (matchCase) return c;
    const lower = c.toLowerCase();
    return lower.length == c.length ? lower : c;
  };
  // What is read of the page, letter by letter, and where each is. Blanks count as one, as they are shown;
  // a line break stands between blocks, where no text goes on.
  let read = '';
  const at = [];
  let blank = true;
  const edge = () => {
    if (read && !read.endsWith('\n')) {
      read += '\n';
      at.push(null);
    }
    blank = true;
  };
  const unread = /^(script|style|noscript|template|textarea|select|iframe|object|video|audio|canvas)$/i;
  const walk = (node, seen) => {
    for (const n of node.childNodes) {
      if (n.nodeType == 3 && seen) {
        const data = n.data, letters = [];
        for (let i = 0; i < data.length; i++) {
          let c = data[i];
          if (/\s/.test(c)) {
            if (blank) continue;
            c = ' ';
            blank = true;
          } else {
            blank = false;
          }
          letters.push(fold(c));
          at.push([n, i]);
        }
        read += letters.join('');
      } else if (n.nodeType == 1 && !unread.test(n.localName)) {
        const style = getComputedStyle(n);
        if (style.display == 'none') continue;
        const inside = /^(inline$|contents|ruby)/.test(style.display) && n.localName != 'br';
        if (!inside) edge();
        walk(n, style.visibility == 'visible');
        if (!inside) edge();
      }
    }
  };
  if (document.body) walk(document.body, true);
  const wanted = [...text.replace(/\s+/g, ' ')].map(c => [...c].map(fold).join('')).join('');
  const found = [];
  if (wanted) {
    for (let i = read.indexOf(wanted); i >= 0; i = read.indexOf(wanted, i + wanted.length)) found.push(i);
  }
  const selection = getSelection();
  if (!found.length) {
    selection.removeAllRanges();
    return '0/0';
  }
  // The first from the selection on: with it, or after it when it is the one shown already.
  const from = selection.rangeCount ? selection.getRangeAt(0) : null;
  const side = i => {
    const [node, offset] = at[found[i]];
    const side = from.comparePoint(node, offset);
    return side == 0 && node == from.startContainer && offset == from.startOffset ? 0 : side || 1;
  };
  let which = forward ? 0 : found.length - 1;
  if (from && document.body.contains(from.startContainer)) {
    let low = 0, high = found.length;
    const before = again && forward ? s => s <= 0 : s => s < 0;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (before(side(middle))) low = middle + 1; else high = middle;
    }
    which = again && !forward ? (low || found.length) - 1 : low % found.length;
  }
  const [first, start] = at[found[which]];
  const [last, end] = at[found[which] + wanted.length - 1];
  selection.setBaseAndExtent(first, start, last, end + 1);
  const shown = () => {
    const box = selection.getRangeAt(0).getBoundingClientRect();
    return box.top >= 0 && box.left >= 0 && box.bottom <= innerHeight && box.right <= innerWidth ? null : box;
  };
  // Into view within every box that scrolls, and then in the window.
  first.parentElement.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' });
  const box = shown();
  if (box) scrollBy({ top: box.top - innerHeight / 2, left: box.right > innerWidth || box.left < 0 ? box.left - innerWidth / 2 : 0, behavior: 'instant' });
  return `${which + 1}/${found.length}`;
})(__ASKED__)
