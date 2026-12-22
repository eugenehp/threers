// Video cards: a card with `data-clip` (set by the site staging where
// web/examples/clips/<name>.mp4 exists) plays that clip over its picture —
// on hover or keyboard focus with a mouse, and for whichever card is most in
// view on a touch screen, one at a time. Nothing plays for reduced motion or
// Save-Data, and a clip is fetched only when it is first played.

const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
const saveData = navigator.connection?.saveData;
const finePointer = matchMedia('(hover: hover) and (pointer: fine)').matches;

function videoFor(card) {
    let v = card.querySelector('video');
    if (v) return v;
    const img = card.querySelector('img');
    v = document.createElement('video');
    Object.assign(v, { muted: true, loop: true, playsInline: true, preload: 'none' });
    v.setAttribute('aria-hidden', 'true');
    v.src = card.dataset.clip;
    v.className = 'card-clip';
    img.after(v);
    return v;
}

let playing = null;
function play(card) {
    if (playing && playing !== card) stop(playing);
    playing = card;
    const v = videoFor(card);
    v.play().then(() => card.classList.add('clip-on')).catch(() => { /* autoplay refused */ });
}
function stop(card) {
    const v = card.querySelector('video');
    card.classList.remove('clip-on');
    if (v) v.pause();
    if (playing === card) playing = null;
}

export function startCardVideos(root = document) {
    const cards = [...root.querySelectorAll('.card[data-clip]')];
    if (!cards.length || reduce || saveData) return;
    if (finePointer) {
        for (const card of cards) {
            card.addEventListener('mouseenter', () => play(card));
            card.addEventListener('mouseleave', () => stop(card));
            card.addEventListener('focus', () => play(card));
            card.addEventListener('blur', () => stop(card));
        }
        return;
    }
    // Touch: the card most in view, once it is mostly visible.
    const ratios = new Map();
    const io = new IntersectionObserver((entries) => {
        for (const e of entries) ratios.set(e.target, e.intersectionRatio);
        let best = null, bestRatio = 0.75;
        for (const [card, r] of ratios) if (r > bestRatio && !card.hidden) { best = card; bestRatio = r; }
        if (best) play(best); else if (playing) stop(playing);
    }, { threshold: [0, 0.5, 0.75, 0.9, 1] });
    cards.forEach((c) => io.observe(c));
}
