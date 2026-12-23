// The site pages' theme button: system → light → dark, remembered, with the
// same key as the demos' viewer-theme.js so a choice carries between them.
// Loaded as a classic script in <head> as well, so the stored theme is set
// before the first paint (no flash of the wrong one).
(() => {
    const KEY = 'threers-viewer-theme';
    const ORDER = ['system', 'light', 'dark'];
    const LABEL = { system: '◑ system', light: '☀ light', dark: '☾ dark' };
    const root = document.documentElement;
    let mode = 'system';
    try { mode = localStorage.getItem(KEY) || 'system'; } catch { /* storage blocked */ }
    const apply = () => {
        if (mode === 'system') root.removeAttribute('data-theme');
        else root.setAttribute('data-theme', mode);
        const btn = document.getElementById('theme-btn');
        if (btn) {
            btn.textContent = LABEL[mode];
            btn.setAttribute('aria-label', `Theme: ${mode}`);
        }
    };
    apply();
    addEventListener('DOMContentLoaded', () => {
        apply();
        document.getElementById('theme-btn')?.addEventListener('click', () => {
            mode = ORDER[(ORDER.indexOf(mode) + 1) % ORDER.length];
            try { localStorage.setItem(KEY, mode); } catch { /* storage blocked */ }
            apply();
        });
    });
})();

// Going on through the site without waiting (Chrome's speculation rules;
// other browsers ignore them): a site page a link leads to (the gallery,
// the docs, the changelog, home) is prerendered once the pointer rests on
// the link or presses it, so it opens at once; a demo's page is only
// fetched then — prerendering one would start its wasm and its GPU work for
// a page that may not be opened. Picked by where the links are, not their
// addresses, which a base path may prefix.
(() => {
    if (!HTMLScriptElement.supports?.('speculationrules')) return;
    const site = '.site-header a[href^="/"]:not([href*="playground"]), a[href$="/examples/"], a[href$="/docs/"], a[href*="/docs/"]:not([href*="#"]), a[href$="/changelog/"]';
    const rules = document.createElement('script');
    rules.type = 'speculationrules';
    rules.textContent = JSON.stringify({
        prerender: [{ where: { selector_matches: site }, eagerness: 'moderate' }],
        prefetch: [{ where: { and: [{ href_matches: '/*' }, { not: { selector_matches: site } }] }, eagerness: 'moderate' }],
    });
    document.head.append(rules);
})();

