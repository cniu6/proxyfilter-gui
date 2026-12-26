// Fetch the fonts and start the window's own interface.
import init, { start } from '/pkg/proxyfilter_web.js';

const session = await (await fetch('/api/session')).json();
if (!session.signedIn) {
  location.replace('/');
} else {
  const count = await (await fetch('/api/fonts')).json();
  const fonts = await Promise.all(Array.from({ length: count }, async (_, index) => {
    const answer = await fetch('/api/font/' + index);
    return new Uint8Array(await answer.arrayBuffer());
  }));
  await init();
  start(fonts);
}
