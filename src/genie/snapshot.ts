import { Rect } from './geometry';

export interface ShadowMargins {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

export interface SnapshotOptions {
  expandedEl: HTMLElement;
  shellRect: Rect;
  margins: ShadowMargins;
  shellClassName: string;
  borderRadiusCss: string;
  dpr: number;
  key: string;
}

export interface GenieSnapshot {
  image: HTMLImageElement;
  width: number;
  height: number;
  sourceRect: Rect;
  dpr: number;
  takenAt: number;
  key: string;
  durationMs: number;
}

export const TOP_MARGINS: ShadowMargins = { top: 24, right: 24, bottom: 24, left: 24 };
export const SIDE_MARGINS: ShadowMargins = { top: 24, right: 0, bottom: 24, left: 24 };

const SVG_NS = 'http://www.w3.org/2000/svg';
const XHTML_NS = 'http://www.w3.org/1999/xhtml';

let cachedCssText: string | null = null;
let cachedSheetCount = -1;

interface ViteHotImportMeta {
  hot?: {
    on: (event: string, cb: () => void) => void;
  };
}

const viteHot = (import.meta as unknown as ViteHotImportMeta).hot;
if (viteHot) {
  viteHot.on('vite:afterUpdate', () => {
    cachedCssText = null;
    cachedSheetCount = -1;
  });
}

function getDocumentCssText(): string {
  const sheetCount = document.styleSheets.length;
  if (cachedCssText !== null && cachedSheetCount === sheetCount) {
    return cachedCssText;
  }

  const parts: string[] = [];
  for (let i = 0; i < sheetCount; i++) {
    const sheet = document.styleSheets[i];
    try {
      const rules = sheet.cssRules;
      for (let j = 0; j < rules.length; j++) {
        parts.push(rules[j].cssText);
      }
    } catch {
      // Ignore cross-origin stylesheets that block cssRules access
    }
  }

  parts.push(
    `[data-anim='genie'] .reveal-item { transition: none !important; opacity: 1 !important; transform: none !important; }`,
    `.genie-snap-root { box-sizing: border-box; color: #f4f4f6; -webkit-font-smoothing: antialiased; -moz-osx-font-smoothing: grayscale; }`
  );

  cachedCssText = parts.join('\n');
  cachedSheetCount = sheetCount;
  return cachedCssText;
}

function syncScrollState(origRoot: HTMLElement, cloneRoot: HTMLElement): void {
  const origScrollers = origRoot.querySelectorAll<HTMLElement>('.island-scroll');
  const cloneScrollers = cloneRoot.querySelectorAll<HTMLElement>('.island-scroll');
  const count = Math.min(origScrollers.length, cloneScrollers.length);

  for (let i = 0; i < count; i++) {
    const orig = origScrollers[i];
    const clone = cloneScrollers[i];
    const scrollTop = orig.scrollTop;
    const scrollbarW = Math.max(0, orig.offsetWidth - orig.clientWidth);

    clone.style.overflow = 'hidden';
    if (scrollbarW > 0) {
      const computedPadRight = parseFloat(window.getComputedStyle(orig).paddingRight) || 0;
      clone.style.paddingRight = `${computedPadRight + scrollbarW}px`;
    }

    const inner = clone.firstElementChild as HTMLElement | null;
    if (inner && scrollTop > 0) {
      inner.style.transform = `translateY(-${scrollTop}px)`;
    }
  }
}

function syncFormValues(origRoot: HTMLElement, cloneRoot: HTMLElement): void {
  const origInputs = origRoot.querySelectorAll<HTMLInputElement>('input');
  const cloneInputs = cloneRoot.querySelectorAll<HTMLInputElement>('input');
  const inputCount = Math.min(origInputs.length, cloneInputs.length);
  for (let i = 0; i < inputCount; i++) {
    const orig = origInputs[i];
    const clone = cloneInputs[i];
    if (orig.type === 'checkbox' || orig.type === 'radio') {
      if (orig.checked) clone.setAttribute('checked', 'checked');
      else clone.removeAttribute('checked');
    } else {
      clone.setAttribute('value', orig.value);
    }
  }

  const origAreas = origRoot.querySelectorAll<HTMLTextAreaElement>('textarea');
  const cloneAreas = cloneRoot.querySelectorAll<HTMLTextAreaElement>('textarea');
  const areaCount = Math.min(origAreas.length, cloneAreas.length);
  for (let i = 0; i < areaCount; i++) {
    cloneAreas[i].textContent = origAreas[i].value;
  }

  const origSelects = origRoot.querySelectorAll<HTMLSelectElement>('select');
  const cloneSelects = cloneRoot.querySelectorAll<HTMLSelectElement>('select');
  const selectCount = Math.min(origSelects.length, cloneSelects.length);
  for (let i = 0; i < selectCount; i++) {
    const origOpts = origSelects[i].options;
    const cloneOpts = cloneSelects[i].options;
    const optCount = Math.min(origOpts.length, cloneOpts.length);
    for (let j = 0; j < optCount; j++) {
      if (origOpts[j].selected) cloneOpts[j].setAttribute('selected', 'selected');
      else cloneOpts[j].removeAttribute('selected');
    }
  }
}

/**
 * Captures the always-mounted expanded panel into an untainted HTMLImageElement
 * via SVG <foreignObject> + data: URL (Chromium 130/160 taint blob: and ImageBitmap).
 */
export async function capturePanelSnapshot(opts: SnapshotOptions): Promise<GenieSnapshot> {
  const t0 = performance.now();
  const w = Math.max(1, Math.round(opts.shellRect.w));
  const h = Math.max(1, Math.round(opts.shellRect.h));
  const cssW = w + opts.margins.left + opts.margins.right;
  const cssH = h + opts.margins.top + opts.margins.bottom;
  const dpr = opts.dpr > 0 ? opts.dpr : 1;
  const outW = Math.round(cssW * dpr);
  const outH = Math.round(cssH * dpr);

  const clone = opts.expandedEl.cloneNode(true) as HTMLElement;
  clone.removeAttribute('inert');
  clone.removeAttribute('aria-hidden');
  clone.setAttribute('data-open', 'true');
  clone.setAttribute('data-anim', 'genie');
  clone.style.position = 'relative';
  clone.style.left = 'auto';
  clone.style.right = 'auto';
  clone.style.top = 'auto';
  clone.style.bottom = 'auto';
  clone.style.margin = '0';
  clone.style.opacity = '1';
  clone.style.transform = 'none';
  clone.style.filter = 'none';
  clone.style.willChange = 'auto';
  clone.style.width = `${w}px`;
  clone.style.height = `${h}px`;

  syncScrollState(opts.expandedEl, clone);
  syncFormValues(opts.expandedEl, clone);

  const bodyStyle = window.getComputedStyle(document.body);

  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('xmlns', SVG_NS);
  svg.setAttribute('width', String(outW));
  svg.setAttribute('height', String(outH));
  svg.setAttribute('viewBox', `0 0 ${cssW} ${cssH}`);

  const styleEl = document.createElementNS(SVG_NS, 'style');
  styleEl.textContent = getDocumentCssText();
  svg.appendChild(styleEl);

  const foreignObject = document.createElementNS(SVG_NS, 'foreignObject');
  foreignObject.setAttribute('x', '0');
  foreignObject.setAttribute('y', '0');
  foreignObject.setAttribute('width', String(cssW));
  foreignObject.setAttribute('height', String(cssH));

  const outerRoot = document.createElementNS(XHTML_NS, 'div');
  outerRoot.setAttribute('xmlns', XHTML_NS);
  outerRoot.className = 'genie-snap-root';
  outerRoot.style.width = `${cssW}px`;
  outerRoot.style.height = `${cssH}px`;
  outerRoot.style.padding = `${opts.margins.top}px ${opts.margins.right}px ${opts.margins.bottom}px ${opts.margins.left}px`;
  outerRoot.style.boxSizing = 'border-box';
  outerRoot.style.background = 'transparent';
  outerRoot.style.fontFamily = bodyStyle.fontFamily;
  // Use unitless line-height (getComputedStyle returns px e.g. "24px" which inflates 11px children!)
  const bodyFontPx = parseFloat(bodyStyle.fontSize) || 16;
  const bodyLinePx = parseFloat(bodyStyle.lineHeight);
  outerRoot.style.lineHeight =
    Number.isFinite(bodyLinePx) && bodyFontPx > 0
      ? String(+(bodyLinePx / bodyFontPx).toFixed(4))
      : '1.5';

  const shellWrapper = document.createElementNS(XHTML_NS, 'div');
  shellWrapper.className = opts.shellClassName;
  shellWrapper.setAttribute('data-anim', 'genie');
  shellWrapper.setAttribute(
    'style',
    `width:${w}px;height:${h}px;${opts.borderRadiusCss};position:relative;overflow:hidden;transition:none;`
  );
  shellWrapper.appendChild(clone);
  outerRoot.appendChild(shellWrapper);
  foreignObject.appendChild(outerRoot);
  svg.appendChild(foreignObject);

  const xml = new XMLSerializer().serializeToString(svg);
  const url = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(xml)}`;

  const image = new Image();
  image.src = url;
  await image.decode();

  const durationMs = +(performance.now() - t0).toFixed(2);
  const sourceRect: Rect = {
    x: opts.shellRect.x - opts.margins.left,
    y: opts.shellRect.y - opts.margins.top,
    w: cssW,
    h: cssH,
  };

  return {
    image,
    width: image.naturalWidth,
    height: image.naturalHeight,
    sourceRect,
    dpr,
    takenAt: performance.now(),
    key: opts.key,
    durationMs,
  };
}
