// A small highlighter for the site's code blocks: keywords, strings, numbers,
// comments, types (capitalised) and calls (an identifier before `(`, or a Rust
// macro's `!`). `<pre data-lang="rust|js|python|sh|wgsl|toml">`; any other
// language is left as it is.

const keywords = {
    rust: 'as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while',
    js: 'async await break case catch class const continue default else export extends false finally for from function if import in instanceof let new null of return static super switch this throw true try typeof undefined var while yield',
    python: 'and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return True try while with yield',
    sh: 'case do done elif else esac export fi for function if in then until while',
    wgsl: 'alias break case const continue default discard else enable false fn for if let loop override return struct switch true var while',
    toml: 'true false',
};
keywords.ts = keywords.js;
keywords.javascript = keywords.js;
keywords.typescript = keywords.js;
keywords.py = keywords.python;
keywords.bash = keywords.sh;
keywords.shell = keywords.sh;

const lineComment = { python: '#', py: '#', sh: '#', bash: '#', shell: '#', toml: '#' };

const tokens = (lang) => new RegExp(
    `(${lineComment[lang] ?? '\\/\\/'}[^\\n]*|\\/\\*[\\s\\S]*?\\*\\/)|` +
    /("(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`)|\b(0x[0-9a-fA-F_]+|\d[\d_]*(?:\.\d+)?(?:e[+-]?\d+)?)\b|([A-Za-z_]\w*)(?=\s*([(!])?)/.source,
    'g');

const escape = (t) => t.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const span = (cls, t) => `<span class="${cls}">${escape(t)}</span>`;

/** Highlight one `<pre>` in place, in `lang`. */
export function highlight(pre, lang = pre.dataset.lang) {
    if (!keywords[lang]) return;
    const kw = new Set(keywords[lang].split(' '));
    // Rust's lifetimes and chars share a quote; a `'a` with no closing quote
    // nearby is a lifetime, so leave single quotes alone there.
    const re = tokens(lang);
    const text = pre.textContent;
    let html = '', at = 0;
    for (const m of text.matchAll(re)) {
        const [all, comment, string, number, ident, call] = m;
        if (string && lang === 'rust' && all[0] === '\'' && all.length > 4) continue;
        html += escape(text.slice(at, m.index));
        at = m.index + all.length;
        html += comment ? span('c', all)
            : string ? span('s', all)
            : number ? span('n', all)
            : kw.has(ident) ? span('k', all)
            : call ? span('f', all)
            : /^[A-Z]/.test(ident) ? span('t', all)
            : escape(all);
    }
    pre.innerHTML = html + escape(text.slice(at));
}

/** Every `<pre data-lang>` under `root`, and the docs' `<pre><code class="language-…">`. */
export function highlightAll(root = document) {
    for (const pre of root.querySelectorAll('pre[data-lang]')) highlight(pre);
    for (const code of root.querySelectorAll('pre > code[class*="language-"]')) {
        const lang = code.className.match(/language-(\w+)/)[1];
        highlight(code, lang);
    }
}
