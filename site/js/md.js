// 小型 Markdown 渲染器：只覆盖本仓库文档用到的写法。
// 正文里的 HTML 原样透传，页面插入前必须再过一遍 docs.js 里的白名单清理。
(function (root) {
  'use strict';
  const esc = (s) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
  const TAG = /<\/?[a-zA-Z][\w-]*(?:\s+[\w:-]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'=<>`]+))?)*\s*\/?>|<!--[\s\S]*?-->/g;
  const BLOCK_HTML = /^\s{0,3}<\/?(?:address|article|blockquote|br|details|div|h[1-6]|hr|img|li|ol|p|picture|pre|source|summary|sub|table|tbody|td|th|thead|tr|ul|a|!--)(?=[\s/>-]|$)/i;

  // 标题的锚点按 GitHub 的规则生成，文档里的 #链接 才对得上。
  const slug = (text) =>
    text
      .replace(TAG, '')
      .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
      .replace(/[`*]/g, '')
      .trim()
      .toLowerCase()
      .replace(/[^\p{L}\p{N}\p{M}\s_-]/gu, '')
      .replace(/\s/g, '-');

  function inline(src) {
    const kept = [];
    const keep = (html) => `\u0000${kept.push(html) - 1}\u0000`;
    const unwrap = (str) => {
      let out = str;
      while (/\u0000\d+\u0000/.test(out)) out = out.replace(/\u0000(\d+)\u0000/g, (m, i) => kept[+i]);
      return out;
    };
    const unesc = (str) => str.replace(/&(?:quot|lt|gt|amp);/g, (e) => ({ '&quot;': '"', '&lt;': '<', '&gt;': '>', '&amp;': '&' })[e]);
    const decodeEntities = (str) =>
      str
        .replace(/&#(\d+);?/g, (m, d) => String.fromCodePoint(Math.min(+d, 0x10ffff)))
        .replace(/&#x([0-9a-f]+);?/gi, (m, h) => String.fromCodePoint(Math.min(parseInt(h, 16), 0x10ffff)))
        .replace(/&(colon|tab|newline);?/gi, (m, n) => ({ colon: ':', tab: '\t', newline: '\n' })[n.toLowerCase()]);
    const plainAttr = (str) => unesc(unwrap(str).replace(TAG, ''));
    const unsafeScheme = (href) => /^(?:javascript|vbscript|data):/i.test(decodeEntities(href).replace(/[\u0000-\u0020]+/g, ''));
    let s = src.replace(/(`+)([\s\S]*?[^`])\1(?!`)/g, (m, ticks, code) => keep(`<code>${esc(code.replace(/^ (.*) $/, '$1'))}</code>`));
    s = s.replace(/\\([\\`*_{}[\]()#+\-.!|<>~])/g, (m, c) => keep(esc(c)));
    s = s.replace(TAG, (m) => keep(m));
    s = s.replace(/<((?:https?|mailto):[^\s<>]+)>/g, (m, url) => keep(`<a href="${esc(url)}">${esc(url)}</a>`));
    s = esc(s).replace(/&amp;(#?\w+;)/g, '&$1');
    const url = '((?:[^\\s()]|\\([^\\s()]*\\))+)(?:\\s+&quot;[^&]*&quot;)?';
    s = s.replace(new RegExp(`!\\[([^\\]]*)\\]\\(${url}\\)`, 'g'), (m, alt, href) => {
      const cleanHref = plainAttr(href);
      return unsafeScheme(cleanHref) ? esc(plainAttr(alt)) : keep(`<img src="${esc(cleanHref)}" alt="${esc(plainAttr(alt))}">`);
    });
    s = s.replace(new RegExp(`\\[((?:[^\\[\\]]|\\[[^\\]]*\\])*)\\]\\(${url}\\)`, 'g'), (m, text, href) => {
      const cleanHref = plainAttr(href);
      return (unsafeScheme(cleanHref) ? keep('<a>') : keep(`<a href="${esc(cleanHref)}">`)) + text + keep('</a>');
    });
    s = s.replace(/\*\*(?=\S)([\s\S]*?\S)\*\*/g, '<strong>$1</strong>');
    s = s.replace(/\*(?=[^\s*])([^*]*?[^\s*])\*/g, '<em>$1</em>');
    s = s.replace(/~~(?=\S)([\s\S]*?\S)~~/g, '<del>$1</del>');
    s = s.replace(/(^|[\s（(：:])((?:https?:\/\/)[^\s<>（）]*[^\s<>（）.,;:!?。，；：！？)\]'"])/g, (m, pre, link) => `${pre}<a href="${link}">${link}</a>`);
    // 占位符可能套着占位符（链接文字里的代码），反复换回。
    return unwrap(s);
  }

  const cells = (line) =>
    line
      .trim()
      .replace(/^\|/, '')
      .replace(/(^|[^\\])\|$/, '$1')
      .split(/(?<!\\)\|/)
      .map((c) => c.trim().replace(/\\\|/g, '|'));

  const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])(\s+|$)(.*)$/;
  const FENCE = /^(\s{0,3})(`{3,}|~{3,})\s*([\w+-]*)/;
  const isTableRule = (line) => /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/.test(line || '') && /[|:]/.test(line);
  const startsBlock = (line, next) =>
    FENCE.test(line) || /^\s{0,3}#{1,6}\s/.test(line) || /^\s{0,3}>/.test(line) || ITEM.test(line) || BLOCK_HTML.test(line) || /^\s{0,3}([-*_])(\s*\1){2,}\s*$/.test(line) || (line.includes('|') && isTableRule(next));

  // 中文换行处不该多出空格。
  const join = (lines) => lines.join('\n').replace(/([\u3000-\u9fff\uff00-\uffef])\n(?=[\u3000-\u9fff\uff00-\uffef])/g, '$1');

  function blocks(lines, ctx, tight) {
    const out = [];
    let i = 0;
    while (i < lines.length) {
      const line = lines[i];
      let m;
      if (!line.trim()) {
        i++;
      } else if ((m = line.match(FENCE))) {
        const body = [];
        const close = new RegExp(`^\\s{0,3}${m[2][0]}{${m[2].length},}\\s*$`);
        for (i++; i < lines.length && !close.test(lines[i]); i++) body.push(lines[i].slice(Math.min(m[1].length, lines[i].length - lines[i].trimStart().length)));
        i++;
        out.push(`<pre><code${m[3] ? ` class="lang-${m[3]}"` : ''}>${esc(body.join('\n'))}</code></pre>`);
      } else if ((m = line.match(/^\s{0,3}(#{1,6})\s+(.*?)(?:\s+#+)?\s*$/))) {
        const level = m[1].length;
        let id = slug(m[2]) || 'section';
        const n = ctx.seen[id] || 0;
        ctx.seen[id] = n + 1;
        if (n) id += `-${n}`;
        ctx.headings.push({ level, id, text: m[2].replace(TAG, '').replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1').replace(/[`*]/g, '') });
        out.push(`<h${level} id="${esc(id)}">${inline(m[2])}</h${level}>`);
        i++;
      } else if (/^\s{0,3}([-*_])(\s*\1){2,}\s*$/.test(line)) {
        out.push('<hr>');
        i++;
      } else if (/^\s{0,3}>/.test(line)) {
        const body = [];
        for (; i < lines.length && /^\s{0,3}>/.test(lines[i]); i++) body.push(lines[i].replace(/^\s{0,3}>\s?/, ''));
        out.push(`<blockquote>${blocks(body, ctx)}</blockquote>`);
      } else if (line.includes('|') && isTableRule(lines[i + 1])) {
        const head = cells(line);
        const align = cells(lines[i + 1]).map((c) => (/^:-+:$/.test(c) ? 'center' : /-:$/.test(c) ? 'right' : ''));
        const cell = (tag, text, n) => `<${tag}${align[n] ? ` align="${align[n]}"` : ''}>${inline(text)}</${tag}>`;
        const rows = [];
        for (i += 2; i < lines.length && lines[i].trim() && lines[i].includes('|'); i++) {
          const row = cells(lines[i]);
          rows.push(`<tr>${head.map((h, n) => cell('td', row[n] || '', n)).join('')}</tr>`);
        }
        out.push(`<table><thead><tr>${head.map((h, n) => cell('th', h, n)).join('')}</tr></thead><tbody>${rows.join('')}</tbody></table>`);
      } else if ((m = line.match(ITEM))) {
        const indent = m[1].length;
        const ordered = /\d/.test(m[2]);
        const items = [];
        let loose = false;
        while (i < lines.length) {
          const head = lines[i].match(ITEM);
          if (!head || head[1].length !== indent || /\d/.test(head[2]) !== ordered) break;
          const width = head[1].length + head[2].length + Math.min(head[3].length, 4);
          const body = [head[4]];
          for (i++; i < lines.length; i++) {
            const next = lines[i];
            const lead = next.length - next.trimStart().length;
            if (!next.trim()) {
              const after = lines.slice(i + 1).find((l) => l.trim());
              if (after === undefined || after.length - after.trimStart().length <= indent) break;
              body.push('');
            } else if (lead > indent) body.push(next.slice(Math.min(width, lead)));
            else if (!startsBlock(next, lines[i + 1]) && body[body.length - 1] !== '') body.push(next);
            else break;
          }
          if (body.includes('')) loose = true;
          items.push(body);
          // 项目之间隔一个空行，仍算同一个列表。
          let j = i;
          while (j < lines.length && !lines[j].trim()) j++;
          const sibling = j < lines.length && lines[j].match(ITEM);
          if (j > i && sibling && sibling[1].length === indent && /\d/.test(sibling[2]) === ordered) {
            loose = true;
            i = j;
          }
        }
        const start = ordered ? parseInt(m[2], 10) : 1;
        out.push(`<${ordered ? 'ol' : 'ul'}${start > 1 ? ` start="${start}"` : ''}>${items.map((b) => `<li>${blocks(b, ctx, !loose)}</li>`).join('')}</${ordered ? 'ol' : 'ul'}>`);
      } else if (BLOCK_HTML.test(line)) {
        const body = [];
        for (; i < lines.length && lines[i].trim(); i++) body.push(lines[i]);
        out.push(body.join('\n').replace(/<!--[\s\S]*?-->/g, ''));
      } else {
        const body = [line.trim()];
        for (i++; i < lines.length && lines[i].trim() && !startsBlock(lines[i], lines[i + 1]); i++) body.push(lines[i].trim());
        const html = inline(join(body));
        out.push(tight ? html : `<p>${html}</p>`);
      }
    }
    return out.join('\n');
  }

  function render(src) {
    const ctx = { headings: [], seen: {} };
    const text = String(src).replace(/\r\n?/g, '\n').replace(/\u0000/g, '').replace(/\t/g, '    ');
    return { html: blocks(text.split('\n'), ctx), headings: ctx.headings };
  }

  const api = { render, slug };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.PFMarkdown = api;
})(typeof window !== 'undefined' ? window : globalThis);
