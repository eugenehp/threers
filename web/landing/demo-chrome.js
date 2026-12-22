// What every demo page gets on the site (added by web/scripts/stage-site.mjs,
// so the demos' own sources stay as they are):
//
// - A way back. A page with a header nav gets "All demos" and "threers" links
//   there (its old links to the gallery are dropped); a page without one gets
//   a small link in the bottom-left corner.
// - A notice when the browser has no WebGPU and the demo needs it: the script
//   tag's `data-gpu` is what the gallery says the demo wants — 'webgpu',
//   'webgl2' (runs on either) or 'none' (no GPU, or three.js's own WebGL).

const me = document.querySelector('script[src*="demo-chrome"]');
const wants = me?.dataset.gpu || 'webgpu';
const root = new URL('../../', import.meta.url); // the site's root, base path included
const gallery = new URL('examples/', root).href;
const home = root.href;

const isGallery = (a) => {
    const u = new URL(a.href, location.href);
    return u.origin === location.origin && /\/(web\/)?examples\/?$/.test(u.pathname);
};

function addLinks() {
    const nav = document.querySelector('body > header nav, header nav');
    if (nav) {
        for (const a of nav.querySelectorAll('a')) if (isGallery(a)) a.remove();
        const back = Object.assign(document.createElement('a'), { href: gallery, textContent: 'All demos' });
        const site = Object.assign(document.createElement('a'), { href: home, textContent: 'threers' });
        nav.append(back, site);
        return;
    }
    const pill = Object.assign(document.createElement('a'), { href: gallery, textContent: '← threers demos' });
    pill.setAttribute('aria-label', 'All threers demos');
    Object.assign(pill.style, {
        position: 'fixed', left: '10px', bottom: '10px', zIndex: '2147483000',
        padding: '4px 10px', borderRadius: '999px', font: '12px/1.6 system-ui, sans-serif',
        background: 'rgba(14, 17, 22, 0.72)', color: '#e6edf3', textDecoration: 'none',
        border: '1px solid rgba(255, 255, 255, 0.15)', opacity: '0.75', transition: 'opacity 0.2s',
    });
    pill.addEventListener('mouseenter', () => { pill.style.opacity = '1'; });
    pill.addEventListener('mouseleave', () => { pill.style.opacity = '0.75'; });
    document.body.append(pill);
}

async function hasWebGpu() {
    try {
        return !!(navigator.gpu && await navigator.gpu.requestAdapter());
    } catch {
        return false;
    }
}

async function gpuNotice() {
    if (wants !== 'webgpu' || await hasWebGpu()) return;
    const key = 'threers-gpu-notice-dismissed';
    try { if (sessionStorage.getItem(key)) return; } catch { /* storage blocked */ }
    const bar = document.createElement('div');
    bar.setAttribute('role', 'alert');
    Object.assign(bar.style, {
        position: 'fixed', left: '50%', top: '12px', transform: 'translateX(-50%)', zIndex: '2147483001',
        maxWidth: 'min(640px, calc(100vw - 24px))', padding: '10px 36px 10px 14px', borderRadius: '8px',
        font: '14px/1.45 system-ui, sans-serif', color: '#e6edf3', background: 'rgba(22, 27, 34, 0.96)',
        border: '1px solid #30363d', borderLeft: '3px solid #d29922', boxShadow: '0 6px 24px rgba(0,0,0,0.35)',
    });
    const secure = window.isSecureContext ? '' : ' (WebGPU needs https)';
    bar.innerHTML = `<strong>This demo is made for WebGPU</strong>, which this browser doesn't offer${secure}, so it may not run.
        Try a recent Chrome or Edge, or Safari 26 and later — or see <a style="color:#58a6ff" href="${gallery}?q=webgl2">the demos that run on WebGL2</a>.`;
    const close = Object.assign(document.createElement('button'), { type: 'button', textContent: '×' });
    close.setAttribute('aria-label', 'Dismiss');
    Object.assign(close.style, {
        position: 'absolute', right: '6px', top: '4px', border: '0', background: 'none',
        color: '#8b949e', font: '20px/1 system-ui, sans-serif', cursor: 'pointer',
    });
    close.addEventListener('click', () => {
        bar.remove();
        try { sessionStorage.setItem(key, '1'); } catch { /* storage blocked */ }
    });
    bar.append(close);
    document.body.append(bar);
}

addLinks();
gpuNotice();
