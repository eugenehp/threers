// Tiny static file server for the parity test. Serves the repo root so the
// scene HTMLs can `import` from /web/threejs-shim.js etc.

import http from 'http';
import https from 'https';
import { execFileSync } from 'child_process';
import fs from 'fs';
import os from 'os';
import zlib from 'zlib';
import path from 'path';
import { fileURLToPath } from 'url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '..', '..');

const port = process.argv[2] ? parseInt(process.argv[2], 10) : 8087;
// `PKG_DIR=/some/dir`: serve /web/pkg/* from there instead, so a run can test
// a wasm build without overwriting the shared web/pkg.
const pkgDir = process.env.PKG_DIR ? path.resolve(process.env.PKG_DIR) : null;
// Every interface by default, so phones and other machines on the LAN can
// open the examples; `HOST=127.0.0.1` keeps it to this machine.
const host = process.env.HOST || undefined;
// `HTTPS=1`: serve over https, which browsers need before they offer WebGPU
// and WebCodecs to a page opened by the machine's LAN address. The
// certificate is `CERT`/`KEY` when given; otherwise one is made (and remade
// when the addresses change) for localhost, this machine's name and every
// LAN address, in tests/parity/.https/: with mkcert when it is installed,
// so browsers that trust mkcert's CA trust it (`mkcert -install` once; a
// phone needs that CA's rootCA.pem installed too), else self-signed with
// openssl, which browsers warn about once.
const useHttps = ['1', 'true', 'on'].includes(String(process.env.HTTPS).toLowerCase());

/** The LAN's IPv4 addresses, this machine's. */
function lanAddresses() {
    const out = [];
    for (const nets of Object.values(os.networkInterfaces())) {
        for (const n of nets ?? []) if (n.family === 'IPv4' && !n.internal) out.push(n.address);
    }
    return out;
}

/** The key and certificate to serve https with (see `useHttps`). */
function certificate() {
    if (process.env.CERT && process.env.KEY) {
        return { key: fs.readFileSync(process.env.KEY), cert: fs.readFileSync(process.env.CERT) };
    }
    const dir = path.join(__dirname, '.https');
    const names = ['localhost', '127.0.0.1', '::1', `${os.hostname().replace(/\.local$/, '')}.local`, ...lanAddresses()];
    const [keyFile, certFile, namesFile] = ['key.pem', 'cert.pem', 'names.json'].map((f) => path.join(dir, f));
    const fresh = fs.existsSync(certFile) && fs.existsSync(keyFile)
        && fs.existsSync(namesFile) && fs.readFileSync(namesFile, 'utf8') === JSON.stringify(names);
    if (!fresh) {
        fs.mkdirSync(dir, { recursive: true });
        try {
            execFileSync('mkcert', ['-key-file', keyFile, '-cert-file', certFile, ...names], { stdio: 'ignore' });
            console.log(`https: a certificate from mkcert for ${names.join(', ')}`);
        } catch {
            const san = names.map((n) => (/^[\d.]+$|:/.test(n) ? `IP:${n}` : `DNS:${n}`)).join(',');
            execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '825',
                '-keyout', keyFile, '-out', certFile, '-subj', '/CN=threers local',
                '-addext', `subjectAltName=${san}`], { stdio: 'ignore' });
            console.log(`https: a self-signed certificate for ${names.join(', ')} (browsers will warn once; mkcert avoids that)`);
        }
        fs.writeFileSync(namesFile, JSON.stringify(names));
    }
    return { key: fs.readFileSync(keyFile), cert: fs.readFileSync(certFile) };
}

const types = {
    '.html': 'text/html; charset=utf-8',
    '.js':   'application/javascript; charset=utf-8',
    '.mjs':  'application/javascript; charset=utf-8',
    '.wasm': 'application/wasm',
    '.json': 'application/json; charset=utf-8',
    '.css':  'text/css; charset=utf-8',
    '.rs':   'text/plain; charset=utf-8',
    '.png':  'image/png',
    '.svg':  'image/svg+xml',
    '.gif':  'image/gif',
    '.mp4':  'video/mp4',
    '.ttf':  'font/ttf',
    '.otf':  'font/otf',
    '.woff': 'font/woff',
    '.woff2': 'font/woff2',
    '.usdz': 'model/vnd.usdz+zip',
    '.txt':  'text/plain; charset=utf-8',
};

// Compressed copies of the big text and wasm files, kept until the file
// changes: the wasm is ~8 MB raw and ~2.4 MB as brotli, which is most of a
// page's load over Wi-Fi.
const compressed = new Map();
const COMPRESSIBLE = new Set(['.wasm', '.js', '.mjs', '.html', '.css', '.json', '.svg', '.txt', '.usda']);
function encodeFor(req, full, ext, data, mtime) {
    if (!COMPRESSIBLE.has(ext) || data.length < 1024) return null;
    const accept = String(req.headers['accept-encoding'] || '');
    const kind = /\bbr\b/.test(accept) ? 'br' : /\bgzip\b/.test(accept) ? 'gzip' : null;
    if (!kind) return null;
    const key = `${kind}:${full}`;
    const hit = compressed.get(key);
    if (hit && hit.mtime === mtime) return { kind, body: hit.body };
    const body = kind === 'br'
        ? zlib.brotliCompressSync(data, { params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 9 } })
        : zlib.gzipSync(data, { level: 6 });
    compressed.set(key, { mtime, body });
    return { kind, body };
}

function corsHeaders(extra = {}) {
    return {
        'Access-Control-Allow-Origin': '*',
        'Access-Control-Allow-Methods': 'GET, HEAD, OPTIONS',
        ...extra,
    };
}

// The docs pages the site builds from docs/*.md (web/scripts/site-docs.mjs),
// built again here when a guide or the builder is newer than the last build.
const docsPreview = path.join(repoRoot, 'web', 'node_modules', '.cache', 'docs-preview');
function freshDocsPreview() {
    const stamp = path.join(docsPreview, 'docs', '.built');
    const built = fs.existsSync(stamp) ? fs.statSync(stamp).mtimeMs : 0;
    const sources = [
        ...fs.readdirSync(path.join(repoRoot, 'docs')).filter((f) => f.endsWith('.md')).map((f) => path.join(repoRoot, 'docs', f)),
        path.join(repoRoot, 'CHANGELOG.md'), path.join(repoRoot, 'Cargo.toml'),
        ...['site-docs.mjs', 'site-seo.mjs', 'site-changelog.mjs', 'preview-docs.mjs'].map((f) => path.join(repoRoot, 'web', 'scripts', f)),
    ];
    if (sources.some((f) => fs.statSync(f).mtimeMs > built)) {
        execFileSync(process.execPath, [path.join(repoRoot, 'web', 'scripts', 'preview-docs.mjs')], { stdio: 'inherit' });
    }
}

const handler = (req, res) => {
    if (req.method === 'OPTIONS') {
        res.writeHead(204, corsHeaders());
        res.end();
        return;
    }
    let url = req.url.split('?')[0];
    if (url === '/tests/parity' || url === '/tests/parity/') url = '/tests/parity/index.html';
    // The gallery's address on the site (web/scripts/stage-site.mjs); the
    // Rust sources beside it are still served from /examples/.
    if (url === '/examples' || url === '/examples/') url = '/web/examples/index.html';
    // A folder's index.html, as a static host serves it: /web/ is the
    // landing page, /web/fem/ the FEM demo.
    if (url.endsWith('/') && fs.existsSync(path.join(repoRoot, url, 'index.html'))) url += 'index.html';
    if (url === '/') {
        res.writeHead(302, corsHeaders({ Location: '/tests/parity/index.html' }));
        res.end();
        return;
    }
    // /docs/, /docs/<guide>.html and the same under /changelog/; the
    // guides' Markdown and pictures are the repo's.
    const docsPage = (/^\/(docs|changelog)\/?$/.test(url) || /^\/(docs|changelog)\/[\w.-]+\.(html|xml)$/.test(url))
        && !fs.existsSync(path.join(repoRoot, url));
    if (docsPage) {
        try {
            freshDocsPreview();
        } catch (e) {
            res.writeHead(500, corsHeaders({ 'Content-Type': 'text/plain' }));
            res.end(`building the docs pages failed: ${e.message}`);
            return;
        }
        if (!/\.(html|xml)$/.test(url)) url = `${url.replace(/\/$/, '')}/index.html`;
    }
    const fromPkg = pkgDir && url.startsWith('/web/pkg/');
    const root = fromPkg ? pkgDir : docsPage ? docsPreview : repoRoot;
    const full = path.normalize(fromPkg ? path.join(pkgDir, url.slice('/web/pkg/'.length)) : path.join(root, url));
    if (!full.startsWith(root)) {
        res.writeHead(403, corsHeaders({ 'Content-Type': 'text/plain' }));
        res.end('forbidden');
        return;
    }
    fs.stat(full, (statErr, stat) => fs.readFile(full, (err, data) => {
        if (err) {
            if (url === '/tests/parity/out/compare-results.json') {
                res.writeHead(200, corsHeaders({ 'Content-Type': 'application/json; charset=utf-8' }));
                res.end('[]');
                return;
            }
            res.writeHead(404, corsHeaders({ 'Content-Type': 'text/plain' }));
            res.end(`not found: ${url}`);
            return;
        }
        const ext = path.extname(full);
        const mtime = statErr ? 0 : stat.mtimeMs;
        // Validators, so a reload costs a 304 rather than the whole file
        // (and the browser keeps the wasm it compiled last time).
        const etag = `W/"${data.length.toString(16)}-${Math.floor(mtime).toString(16)}"`;
        const headers = corsHeaders({
            'Content-Type': types[ext] || 'application/octet-stream',
            ETag: etag,
            'Last-Modified': new Date(mtime || Date.now()).toUTCString(),
            Vary: 'Accept-Encoding',
        });
        if (ext === '.js' || ext === '.mjs' || ext === '.html' || ext === '.wasm' || ext === '.txt') {
            headers['Cache-Control'] = 'no-cache';
        }
        if (req.headers['if-none-match'] === etag) {
            res.writeHead(304, headers);
            res.end();
            return;
        }
        const packed = encodeFor(req, full, ext, data, mtime);
        if (packed) {
            headers['Content-Encoding'] = packed.kind;
            headers['Content-Length'] = packed.body.length;
            res.writeHead(200, headers);
            res.end(req.method === 'HEAD' ? undefined : packed.body);
            return;
        }
        res.writeHead(200, headers);
        res.end(req.method === 'HEAD' ? undefined : data);
    }));
};
const scheme = useHttps ? 'https' : 'http';
(useHttps ? https.createServer(certificate(), handler) : http.createServer(handler)).listen(port, host, () => {
    console.log(`server: ${scheme}://localhost:${port}`);
    if (!host || host === '0.0.0.0' || host === '::') {
        // The addresses other machines on the network reach it at.
        for (const a of lanAddresses()) console.log(`  on the LAN: ${scheme}://${a}:${port}`);
        if (!useHttps) console.log('  (over plain http on the LAN, browsers allow WebGL2 but not WebGPU or WebCodecs; HTTPS=1 serves https)');
    }
    console.log('Open that URL in Safari — do not open index.html via file://');
});
