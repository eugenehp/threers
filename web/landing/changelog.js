// A release page's filter (web/scripts/site-changelog.mjs): type to keep the
// entries that mention it, or pick a section (Added, Fixed…) with its chip.
// Sections left empty hide, the count says how many show, and `?q=` / `?kind=`
// keep the view in the link. `/` jumps to the box.

const tools = document.querySelector('[data-entry-tools]');
if (tools) {
    const input = tools.querySelector('[data-entry-filter]');
    const buttons = [...tools.querySelectorAll('[data-kind]')];
    const count = tools.querySelector('[data-entry-count]');
    const empty = document.querySelector('[data-entry-empty]');
    const sections = [...document.querySelectorAll('.cl-section')];
    const total = document.querySelectorAll('.cl-section li.entry').length;
    let kind = '';

    const apply = () => {
        const words = input.value.toLowerCase().split(/\s+/).filter(Boolean);
        let shown = 0;
        for (const sec of sections) {
            const inKind = !kind || sec.dataset.kind === kind;
            let inSection = 0;
            for (const li of sec.querySelectorAll('li.entry')) {
                const text = li.textContent.toLowerCase();
                const hit = inKind && words.every((w) => text.includes(w));
                li.hidden = !hit;
                if (hit) inSection++;
            }
            sec.hidden = inSection === 0;
            shown += inSection;
        }
        for (const b of buttons) b.setAttribute('aria-pressed', String(b.dataset.kind === kind));
        count.textContent = words.length || kind ? `${shown} of ${total}` : '';
        empty.hidden = shown !== 0;
        const url = new URL(location.href);
        if (words.length) url.searchParams.set('q', input.value); else url.searchParams.delete('q');
        if (kind) url.searchParams.set('kind', kind); else url.searchParams.delete('kind');
        history.replaceState(null, '', url);
    };

    const params = new URLSearchParams(location.search);
    input.value = params.get('q') || '';
    kind = buttons.some((b) => b.dataset.kind === params.get('kind')) ? params.get('kind') : '';
    input.addEventListener('input', apply);
    for (const b of buttons) {
        b.addEventListener('click', () => {
            kind = b.dataset.kind;
            apply();
        });
    }
    document.querySelector('[data-entry-clear]')?.addEventListener('click', (e) => {
        e.preventDefault();
        input.value = '';
        kind = '';
        apply();
        input.focus();
    });
    addEventListener('keydown', (e) => {
        if (e.key === '/' && document.activeElement?.tagName !== 'INPUT' && !e.metaKey && !e.ctrlKey) {
            e.preventDefault();
            input.focus();
        }
    });
    if (input.value || kind) apply();

    // A link to one entry (#added-12): make sure it is shown, then go to it.
    const target = location.hash ? document.getElementById(location.hash.slice(1)) : null;
    if (target?.classList.contains('entry') && target.hidden) {
        input.value = '';
        kind = '';
        apply();
        target.scrollIntoView();
    }
}
