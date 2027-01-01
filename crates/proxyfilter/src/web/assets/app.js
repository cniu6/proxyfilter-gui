// Fetch the fonts and start the window's own interface.
import init, { start } from './pkg/proxyfilter_web.js';

// Browsers give a page the clipboard only on 127.0.0.1 or HTTPS. Elsewhere copy
// through a hidden box, and say that pasting is blocked.
if (!navigator.clipboard) {
  Object.defineProperty(navigator, 'clipboard', {
    value: {
      writeText(text) {
        const focused = document.activeElement;
        const box = document.createElement('textarea');
        box.value = text;
        box.style.position = 'fixed';
        box.style.opacity = '0';
        document.body.append(box);
        box.select();
        document.execCommand('copy');
        box.remove();
        focused?.focus();
        return Promise.resolve();
      },
      read: () => Promise.reject(new DOMException('blocked', 'NotAllowedError')),
    },
  });
}

const session = await (await fetch('api/session')).json();
if (!session.signedIn) {
  location.replace('./');
} else {
  // Download and compile the WASM module in parallel with font fetches.
  const wasmReady = init();
  const count = await (await fetch('api/fonts')).json();
  const fonts = await Promise.all(Array.from({ length: count }, async (_, index) => {
    const answer = await fetch('api/font/' + index);
    return new Uint8Array(await answer.arrayBuffer());
  }));
  if (fonts.length === 0) {
    // The window cannot draw a letter without one.
    document.body.style.color = '#fff';
    document.body.textContent = session.text.noFont;
  } else {
    await wasmReady;
    start(fonts);
  }
}
