// Runs in an isolated world of every document a Browser tab loads (browser_page_colours.rs).
// In dark mode it gives a page that sets no background of its own light text on the Browser's
// dark page colour, or white under it when the page's own text is dark. `globalThis.__gxPageDark`
// is the Browser's mode, `globalThis.__gxPageBaseDark` the mode the tab was opened in, which is
// the colour Chromium itself puts under a page after each navigation, and
// `globalThis.__gxPageDarkBackground` the dark page colour as `#rrggbb`
// (`BROWSER_PAGE_DARK_BACKGROUND`); all three are set before this script runs.
(() => {
  const state = globalThis;
  if (state.__gxPageColoursRefresh) {
    state.__gxPageColoursRefresh();
    return;
  }
  // A frame shows through to the page around it, so only the page itself is coloured. A frame in
  // a page made dark here gets Chromium's own white backdrop (its colour scheme differs).
  if (window.top !== window) {
    return;
  }

  // The lowest author priority there is: a layer loses to every unlayered rule and `:where` to
  // every selector. `screen` keeps printed pages dark text on paper.
  const rule = (declarations) =>
    `@layer ghostex-page-defaults{@media screen{:where(:root){${declarations}}}}`;
  const darkColour = state.__gxPageDarkBackground;
  const DARK = rule(`color-scheme:dark;background-color:${darkColour}`);
  // The dark colour alone, for a page that brings its own light text: one that asks for the
  // dark scheme itself (a text file does), or one drawn inside a dark box of its own.
  const DARK_UNDER = rule(`background-color:${darkColour}`);
  const LIGHT = rule('background-color:#fff');
  // After the page or the mode changes, every frame is looked at for this long.
  const SETTLE_MS = 3000;
  // And while the page still loads, for at most this long (a page can load forever).
  const LOADING_MS = 30000;
  // How often the page's text is read again while it keeps changing.
  const BUSY_GAP_MS = 250;
  const QUIET_GAP_MS = 2000;
  const MAX_TEXT_NODES = 600;
  const MAX_TEXT_SAMPLES = 120;

  let sheet = null;
  let applied = null;
  let signature = '';
  let wanted = true;
  let frameRequested = false;
  let timerSet = false;
  let lastRun = 0;
  let settleUntil = performance.now() + SETTLE_MS;
  const loadingUntil = performance.now() + LOADING_MS;

  const apply = (css) => {
    if (css === null) {
      if (sheet) {
        sheet.disabled = true;
      }
      applied = null;
      return;
    }
    if (!sheet) {
      sheet = new CSSStyleSheet();
    }
    if (applied !== css) {
      sheet.replaceSync(css);
      applied = css;
    }
    sheet.disabled = false;
    // A page that assigns its own list drops this sheet; put it back in front.
    if (!document.adoptedStyleSheets.includes(sheet)) {
      document.adoptedStyleSheets = [sheet, ...document.adoptedStyleSheets];
    }
  };

  const channels = (color) => {
    const parts = /^rgba?\(([^)]+)\)$/.exec(color);
    if (!parts) {
      return null;
    }
    const values = parts[1].split(/[\s,/]+/).map(Number);
    return values.length >= 3 && values.every(Number.isFinite) ? values : null;
  };
  const alpha = (color) => {
    const values = channels(color);
    return values ? (values[3] ?? 1) : color === 'transparent' ? 0 : 1;
  };
  const luminance = (color) => {
    const values = channels(color);
    if (!values) {
      return null;
    }
    const [r, g, b] = values.slice(0, 3).map((value) => {
      const unit = value / 255;
      return unit <= 0.03928 ? unit / 12.92 : ((unit + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  // Dark text reads better on white than on black below this luminance.
  const isDark = (color) => {
    const value = luminance(color);
    return value !== null && value < 0.179;
  };
  const hasBackground = (style) =>
    style.backgroundImage !== 'none' || alpha(style.backgroundColor) > 0;

  // The dark colour the way a computed style spells it.
  const DARK_RGB = `rgb(${[1, 3, 5].map((at) => parseInt(darkColour.slice(at, at + 2), 16)).join(', ')})`;
  const WHITE = 'rgb(255, 255, 255)';
  // Read with this script's own rule in place (taking it out restyles the whole page), so a
  // root colour or scheme equal to the rule's counts as the rule's.
  const rootHasBackground = (style) =>
    style.backgroundImage !== 'none' ||
    (alpha(style.backgroundColor) > 0 &&
      style.backgroundColor !== (applied === LIGHT ? WHITE : applied ? DARK_RGB : ''));
  const pageDeclaresScheme = (style) =>
    style.colorScheme !== (applied === DARK ? 'dark' : 'normal') ||
    !!document.querySelector('meta[name="color-scheme" i][content]:not([content=""])');

  // A box with its own background over most of the window is the page's background too, as in
  // an app drawn inside one full-size element.
  const wrapperBackground = (root, body) => {
    const width = window.innerWidth;
    const height = window.innerHeight;
    if (!(width > 0 && height > 0)) {
      return null;
    }
    for (const [x, y] of [
      [0.5, 0.5],
      [0.25, 0.3],
      [0.75, 0.7],
    ]) {
      for (const element of document.elementsFromPoint(width * x, height * y)) {
        if (element === root || element === body) {
          continue;
        }
        const box = element.getBoundingClientRect();
        if (box.width < width * 0.6 || box.height < height * 0.6) {
          continue;
        }
        const style = getComputedStyle(element);
        if (style.backgroundImage !== 'none') {
          return 'own';
        }
        if (alpha(style.backgroundColor) >= 0.5) {
          return isDark(style.backgroundColor) ? 'own' : 'light';
        }
      }
    }
    return null;
  };

  // How the page's text reads with the dark scheme on: 'dark' when the text that sits straight
  // on the page's backdrop is mostly dark, 'lost' when light text sits in a light box of the
  // page's own (a white card with no text colour), else 'light'.
  const textUnderDarkScheme = (root, body) => {
    const backdrops = new Map([
      [root, ''],
      [body, ''],
    ]);
    // '' for the page's backdrop, else the nearest box's own background: 'light' or 'own'.
    const backdrop = (element) => {
      if (!element) {
        return '';
      }
      let known = backdrops.get(element);
      if (known === undefined) {
        const style = getComputedStyle(element);
        known =
          style.backgroundImage !== 'none'
            ? 'own'
            : alpha(style.backgroundColor) >= 0.5
              ? isDark(style.backgroundColor)
                ? 'own'
                : 'light'
              : backdrop(element.parentElement);
        backdrops.set(element, known);
      }
      return known;
    };
    let dark = 0;
    let light = 0;
    let lost = 0;
    // An empty page takes the colour its text would have.
    if (isDark(getComputedStyle(body ?? root).color)) {
      dark += 1;
    } else {
      light += 1;
    }
    const walker = document.createTreeWalker(body ?? root, NodeFilter.SHOW_TEXT);
    let visited = 0;
    let sampled = 0;
    while (visited < MAX_TEXT_NODES && sampled < MAX_TEXT_SAMPLES && walker.nextNode()) {
      visited += 1;
      const length = Math.min(walker.currentNode.nodeValue.trim().length, 200);
      const element = walker.currentNode.parentElement;
      if (!length || !element || !element.checkVisibility()) {
        continue;
      }
      const under = backdrop(element);
      if (under === 'own') {
        continue;
      }
      sampled += 1;
      const textIsDark = isDark(getComputedStyle(element).color);
      if (under === 'light') {
        lost += textIsDark ? 0 : length;
      } else if (textIsDark) {
        dark += length;
      } else {
        light += length;
      }
    }
    return lost > 0 ? 'lost' : dark > light ? 'dark' : 'light';
  };

  const cheapSignature = () => {
    const root = document.documentElement;
    if (!root) {
      return `${state.__gxPageDark}|none`;
    }
    const parts = [state.__gxPageDark, state.__gxPageBaseDark, applied];
    for (const element of [root, document.body]) {
      if (element) {
        const style = getComputedStyle(element);
        parts.push(style.backgroundColor, style.backgroundImage, style.colorScheme, style.color);
      }
    }
    return parts.join('|');
  };

  const evaluate = () => {
    lastRun = performance.now();
    const root = document.documentElement;
    // Light mode in a tab opened in light mode: white is under the page already.
    if (!root || (!state.__gxPageDark && !state.__gxPageBaseDark)) {
      apply(null);
      return;
    }
    if (!(root instanceof HTMLHtmlElement)) {
      // A drawing or a raw XML file is made for a white page.
      apply(LIGHT);
      return;
    }
    const body = document.body;
    const rootStyle = getComputedStyle(root);
    if (rootHasBackground(rootStyle) || (body && hasBackground(getComputedStyle(body)))) {
      apply(null);
      return;
    }
    if (!state.__gxPageDark) {
      // Light mode in a tab opened in dark mode: the dark colour is under the page, so white goes
      // on it.
      apply(LIGHT);
      return;
    }
    const wrapper = wrapperBackground(root, body);
    if (wrapper === 'own') {
      // The page's own dark or pictured box: the dark colour around it, also in a tab opened in
      // light mode.
      apply(DARK_UNDER);
      return;
    }
    if (wrapper === 'light') {
      apply(LIGHT);
      return;
    }
    // A page that names its own colour scheme keeps it; Chromium colours its text from there.
    const declared = pageDeclaresScheme(rootStyle);
    apply(declared ? DARK_UNDER : DARK);
    if (textUnderDarkScheme(root, body) !== 'light') {
      apply(LIGHT);
    }
  };

  const run = () => {
    wanted = false;
    evaluate();
    signature = cheapSignature();
  };
  // Every look happens right before a frame is drawn, never from a timer or an event. A page
  // that is still waiting for its style sheets draws no frames, so it is not judged (and turned
  // dark, which makes Chromium paint its own dark grey under it) before it can show anything;
  // and a style sheet that just arrived is seen before the frame that first draws with it.
  const requestFrame = () => {
    if (!frameRequested) {
      frameRequested = true;
      requestAnimationFrame(onFrame);
    }
  };
  const onFrame = () => {
    frameRequested = false;
    const now = performance.now();
    const watching =
      now < settleUntil || (document.readyState !== 'complete' && now < loadingUntil);
    const gap = watching ? BUSY_GAP_MS : QUIET_GAP_MS;
    // A change of the page's own colours is acted on at once; reading its text again waits.
    if (cheapSignature() !== signature || (wanted && now - lastRun >= gap)) {
      run();
    } else if (wanted && !timerSet) {
      timerSet = true;
      setTimeout(
        () => {
          timerSet = false;
          requestFrame();
        },
        lastRun + gap - now,
      );
    }
    if (watching) {
      requestFrame();
    }
  };
  const schedule = () => {
    wanted = true;
    requestFrame();
  };
  const settle = () => {
    settleUntil = performance.now() + SETTLE_MS;
    schedule();
  };

  // The Browser's mode changed: a page that is already drawn changes at once.
  state.__gxPageColoursRefresh = () => {
    settle();
    if (document.readyState === 'complete') {
      run();
    }
  };
  new MutationObserver(schedule).observe(document, {
    subtree: true,
    childList: true,
    attributes: true,
  });
  document.addEventListener(
    'load',
    (event) => {
      const name = event.target?.nodeName;
      if (name === 'LINK' || name === 'STYLE') {
        settle();
      }
    },
    true,
  );
  document.addEventListener('DOMContentLoaded', settle);
  window.addEventListener('load', settle);
  window.addEventListener('pageshow', settle);
  window.addEventListener('resize', schedule);
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', settle);
  requestFrame();
})();
