// 多语言。简体中文和英文写在页面与脚本里；其他语言按需加载两份表：
// i18n/app-<语言>.js（应用自己的界面文字，发布时生成）和 i18n/<语言>.js（本网页的文字，按英文原句查）。
(function () {
  'use strict';
  const LANGS = [
    ['zh-CN', '简体中文'],
    ['zh-TW', '繁體中文'],
    ['en', 'English'],
    ['ja', '日本語'],
    ['ko', '한국어'],
    ['fr', 'Français'],
    ['de', 'Deutsch'],
    ['es', 'Español'],
    ['pt-BR', 'Português (BR)'],
    ['ru', 'Русский'],
    ['uk', 'Українська'],
    ['tr', 'Türkçe'],
    ['ar', 'العربية'],
    ['he', 'עברית'],
  ];
  const CODES = LANGS.map((l) => l[0]);
  const RTL = ['ar', 'he'];
  const html = document.documentElement;
  const app = (window.PFApp = window.PFApp || {});
  const site = (window.PFSiteText = window.PFSiteText || {});

  const fill = (text, vars) => (vars ? text.replace(/\{(\w+)\}/g, (m, k) => (k in vars ? vars[k] : m)) : text);
  const lang = () => (CODES.includes(html.lang) ? html.lang : 'zh-CN');

  // 应用里现成的英文原句 → 当前语言，网页文字撞上时直接沿用。
  const byEnglish = {};
  function fromApp(english) {
    const code = lang();
    if (!byEnglish[code] && app[code] && app.en) {
      byEnglish[code] = new Map(Object.entries(app.en).map(([k, v]) => [v, app[code][k]]));
    }
    return byEnglish[code]?.get(english);
  }

  // 本网页的句子。
  function t(zh, english, vars) {
    const code = lang();
    const text = code === 'zh-CN' ? zh : code === 'en' ? english : (site[code]?.[english] ?? fromApp(english) ?? english);
    return fill(text, vars);
  }
  // 应用的句子，按它自己的键名取。
  function a(key, vars) {
    return fill(app[lang()]?.[key] ?? app.en?.[key] ?? app['zh-CN']?.[key] ?? key, vars);
  }

  const loaded = new Map();
  function script(src) {
    if (!loaded.has(src)) {
      loaded.set(
        src,
        new Promise((done) => {
          const s = document.createElement('script');
          s.src = src;
          s.onload = () => done(true);
          s.onerror = () => {
            loaded.delete(src);
            s.remove();
            done(false);
          };
          document.head.appendChild(s);
        }),
      );
    }
    return loaded.get(src);
  }
  function load(code) {
    const need = [];
    if (!app[code]) need.push(script(`i18n/app-${code}.js`));
    if (code !== 'zh-CN' && code !== 'en' && !site[code]) need.push(script(`i18n/${code}.js`));
    return Promise.all(need);
  }

  // 页面里写死的文字：data-en 是英文，原内容是中文。
  function apply(scope) {
    const root = scope || document;
    for (const n of root.querySelectorAll('[data-en]')) {
      if (n.dataset.zh === undefined) n.dataset.zh = n.innerHTML;
      n.innerHTML = t(n.dataset.zh, n.dataset.en);
    }
    for (const [attr, key] of [['aria-label', 'Aria'], ['placeholder', 'Placeholder'], ['title', 'Title']]) {
      for (const n of root.querySelectorAll(`[data-en-${key.toLowerCase()}]`)) {
        if (n.dataset[`zh${key}`] === undefined) n.dataset[`zh${key}`] = n.getAttribute(attr) || '';
        n.setAttribute(attr, t(n.dataset[`zh${key}`], n.dataset[`en${key}`]));
      }
    }
  }

  function stored() {
    try {
      const v = localStorage.getItem('pf-lang');
      return v === 'zh' ? 'zh-CN' : v;
    } catch (e) {
      return null;
    }
  }
  function detect() {
    const saved = stored();
    if (CODES.includes(saved)) return saved;
    for (const raw of navigator.languages?.length ? navigator.languages : [navigator.language || 'zh-CN']) {
      const tag = raw.toLowerCase();
      if (/^zh\b.*(tw|hk|mo|hant)/.test(tag)) return 'zh-TW';
      if (tag.startsWith('zh')) return 'zh-CN';
      if (tag.startsWith('iw')) return 'he';
      const hit = CODES.find((c) => c.toLowerCase().split('-')[0] === tag.split('-')[0]);
      if (hit) return hit;
    }
    return 'en';
  }

  let wanted = null;
  const listeners = [];
  async function set(code, remember) {
    if (!CODES.includes(code)) return;
    wanted = code;
    await load(code);
    // 加载途中又选了别的语言。
    if (wanted !== code) return;
    html.lang = code;
    html.dir = RTL.includes(code) ? 'rtl' : 'ltr';
    if (remember) {
      try {
        localStorage.setItem('pf-lang', code);
      } catch (e) {
        /* 隐私模式下不记忆 */
      }
    }
    apply();
    listeners.forEach((f) => f(code));
    document.dispatchEvent(new CustomEvent('pf:lang'));
  }

  // 顶栏的语言菜单。
  function menu(box) {
    const button = box.querySelector('button');
    const list = document.createElement('div');
    list.className = 'lang-list';
    list.setAttribute('role', 'menu');
    list.hidden = true;
    box.appendChild(list);
    const close = () => {
      list.hidden = true;
      button.setAttribute('aria-expanded', 'false');
    };
    const draw = () => {
      list.innerHTML = LANGS.map(([code, name]) => `<button type="button" role="menuitemradio" lang="${code}" data-lang="${code}" aria-checked="${code === lang()}">${name}</button>`).join('');
      const current = box.querySelector('[data-lang-name]');
      if (current) current.textContent = LANGS.find((l) => l[0] === lang())[1];
    };
    button.setAttribute('aria-haspopup', 'menu');
    button.setAttribute('aria-expanded', 'false');
    button.addEventListener('click', () => {
      list.hidden = !list.hidden;
      button.setAttribute('aria-expanded', String(!list.hidden));
      draw();
    });
    list.addEventListener('click', (e) => {
      const code = e.target.dataset.lang;
      if (!code) return;
      close();
      set(code, true);
    });
    document.addEventListener('click', (e) => !box.contains(e.target) && close());
    box.addEventListener('keydown', (e) => e.key === 'Escape' && (close(), button.focus()));
    listeners.push(draw);
    draw();
  }

  window.PFI18N = { LANGS, t, a, set, apply, detect, menu, lang };
})();
