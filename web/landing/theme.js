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
