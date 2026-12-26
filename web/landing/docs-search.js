// Search on the docs pages: Pagefind's UI over the index the site staging
// builds into /pagefind/ (web/scripts/stage-site.mjs). Where there is no index
// (the dev server, or a staging without it) the search box is taken away.
// Every `[data-search]` element on the page becomes a search box.

const root = new URL('../../', import.meta.url); // the site's root, base path included
const boxes = [...document.querySelectorAll('[data-search]')];

function loadScript(src) {
    return new Promise((resolve, reject) => {
        const s = document.createElement('script');
        s.src = src;
        s.onload = resolve;
        s.onerror = () => reject(new Error(`no search index at ${src}`));
        document.head.append(s);
    });
}

// (in a function: top-level await needs Safari 15)
(async () => {
    if (boxes.length) {
        try {
            const css = document.createElement('link');
            css.rel = 'stylesheet';
            css.href = new URL('pagefind/pagefind-ui.css', root).href;
            document.head.append(css);
            await loadScript(new URL('pagefind/pagefind-ui.js', root).href);
            boxes.forEach((el, i) => {
                el.id ||= `search-${i}`;
                // eslint-disable-next-line no-undef
                new PagefindUI({
                    element: `#${el.id}`,
                    baseUrl: root.pathname,
                    showSubResults: true,
                    showImages: false,
                    resetStyles: false,
                    translations: { placeholder: 'Search the docs and demos' },
                });
            });
        } catch {
            for (const el of boxes) el.remove();
        }
    }
})();
