// Finds the article of a page and gives its text, for the reading view. Run in the page, whose
// scripts may have changed what is used here: the window takes the answer for a stranger's words.
// `probe`: only whether there is one.
(probe => {
  const OUT = 'nav,aside,footer,form,button,input,select,textarea,script,style,noscript,template,iframe,object,svg,canvas,video,audio,dialog,[hidden],[aria-hidden="true"],[role="navigation"],[role="complementary"],[role="banner"],[role="dialog"],[role="search"]';
  const NOISE = /(^|[-_\s])(comments?|promo|related|recommended|shar(e|ing)|social|sidebar|newsletter|subscribe|cookies?|consent|adverts?|ads?|sponsored|breadcrumbs?|pager|pagination|popup|modal|toc|editsection|reflist|navbox|catlinks|hatnote|ambox|infobox)([-_\s]|$)/i;
  const noise = e => e.matches(OUT) || (e.tagName !== 'BODY' && e.tagName !== 'ARTICLE' && NOISE.test(e.id + ' ' + (e.getAttribute('class') || '')));
  const inNoise = (e, top) => { for (; e && e !== top; e = e.parentElement) if (noise(e)) return true; return false; };
  const size = e => e.textContent.trim().length;

  // Each long paragraph speaks for what it is in, and half as much for what that is in.
  const scores = new Map();
  let total = 0, count = 0;
  for (const p of document.querySelectorAll('p,pre,blockquote,td>br:first-of-type')) {
    const of = p.tagName === 'BR' ? p.parentElement : p;
    if (inNoise(of, document.body)) continue;
    let links = 0;
    for (const a of of.querySelectorAll('a')) links += size(a);
    const own = size(of) - links;
    if (own < 60) continue;
    total += own; count += 1;
    const score = 1 + Math.min(own / 100, 4);
    let up = of.parentElement;
    for (const part of [1, 0.5, 0.25]) {
      if (!up || up === document.documentElement) break;
      scores.set(up, (scores.get(up) || 0) + score * part);
      up = up.parentElement;
    }
  }
  if (count < 3 || total < 900) return '';
  let best = null, most = 0;
  for (const [e, score] of scores) if (score > most) { best = e; most = score; }
  // Its sections may be boxes of their own: then it is what holds them.
  const within = e => { let n = 0; for (const p of e.querySelectorAll('p')) if (size(p) > 59 && !inNoise(p, e)) n += size(p); return n; };
  while (best.parentElement && best !== document.body && within(best) < total * 0.6) best = best.parentElement;
  if (probe) return 'yes';

  const blocks = [], whole = size(best);
  let line = null, left = 400000;
  const clean = s => s.replace(/\s+/g, ' ');
  const end = () => {
    if (line) {
      const s = line.s;
      if (s.length) { s[0][0] = s[0][0].trimStart(); s[s.length - 1][0] = s[s.length - 1][0].trimEnd(); }
      line.s = s.filter(part => part[0]);
      if (line.s.length) blocks.push(line);
    }
    line = null;
  };
  const put = (text, style, href, kind) => {
    if (left <= 0) return;
    text = text.slice(0, left);
    left -= text.length;
    if (!line) line = { ...kind, s: [] };
    const last = line.s[line.s.length - 1];
    if (last && last[1] === style && last[2] === href) last[0] = clean(last[0] + text);
    else if (text.trim() || last) line.s.push([text, style, href]);
  };
  const BLOCK = /^(block|flex|grid|list-item|table|table-row|table-cell|table-caption|flow-root)$/;
  // Styles: 1 bold, 2 italic, 4 code.
  const walk = (node, style, href, kind) => {
    for (const child of node.childNodes) {
      if (child.nodeType === 3) { const t = clean(child.data); if (t) put(t, style, href, kind); continue; }
      if (child.nodeType !== 1 || noise(child)) continue;
      const tag = child.tagName, look = getComputedStyle(child);
      if (look.display === 'none' || look.visibility === 'hidden') continue;
      if (tag === 'BR') { end(); continue; }
      // One that holds most of the text is there to place it; of any other the cells say little alone.
      if (tag === 'TABLE' && size(child) < whole / 2) continue;
      if (tag === 'PRE') { end(); const t = child.textContent.replace(/\s+$/, '').slice(0, left); left -= t.length; if (t) blocks.push({ t: 'code', s: [[t, 4, '']] }); continue; }
      let next = kind;
      const h = /^H([1-6])$/.exec(tag);
      if (h) next = { t: 'head', n: +h[1] };
      else if (tag === 'LI') {
        const list = child.parentElement, items = [...list.children].filter(e => e.tagName === 'LI');
        let deep = 0;
        for (let e = list; e && e !== best; e = e.parentElement) if (/^[UO]L$/.test(e.tagName)) deep++;
        next = { t: 'item', n: list.tagName === 'OL' ? items.indexOf(child) + (list.start || 1) : 0, deep };
      } else if (tag === 'BLOCKQUOTE') next = { t: 'quote' };
      else if (tag === 'FIGCAPTION' || tag === 'CAPTION') next = { t: 'note' };
      const apart = BLOCK.test(look.display) || next !== kind;
      if (apart) end();
      let s = style, a = href;
      if (!h && (tag === 'B' || tag === 'STRONG')) s |= 1;
      if (tag === 'I' || tag === 'EM' || tag === 'CITE') s |= 2;
      if (tag === 'CODE' || tag === 'KBD' || tag === 'SAMP') s |= 4;
      if (tag === 'A' && /^https?:$/.test(child.protocol)) a = child.href;
      walk(child, s, a, next);
      if (apart) end();
    }
  };
  walk(best, 0, '', { t: 'text' });
  end();
  const meta = name => { const e = document.querySelector(`meta[name="${name}"],meta[property="${name}"]`); return e ? e.content || '' : ''; };
  // A site can have its own name in a heading above the article's: the page's title begins with the right one.
  const heads = [...document.querySelectorAll('h1'), ...best.querySelectorAll('h2')].filter(e => size(e) && !inNoise(e, document.body));
  const named = document.title.trim().toLowerCase();
  const first = heads.find(e => named.startsWith(clean(e.textContent).trim().toLowerCase())) || heads.find(e => e.tagName === 'H1');
  return JSON.stringify({
    title: clean(first ? first.textContent : meta('og:title') || document.title).trim().slice(0, 400),
    by: clean(meta('author') || meta('article:author')).trim().slice(0, 200),
    lang: document.documentElement.lang || '',
    blocks: blocks.slice(0, 5000),
  });
})