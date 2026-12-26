# Deploying to the web

Part of the [threers](../README.md) documentation.

A threers page is static files: HTML, ES modules and one `.wasm`. Any CDN
serves it. What decides how fast it loads is three things the host has to get
right — the wasm's content type, its caching, and when its download starts —
and `web/scripts/stage-site.mjs` sets all three up.

## Staging a site

```bash
VARIANT=mini ./web/build.sh             # or full; see "Which wasm" below
node web/scripts/stage-site.mjs         # → site/ (OUT=… to put it elsewhere)
```

Or every demo the examples gallery links, each with its own wasm, in one go:

```bash
web/build-site.sh                       # → site/
BASE=/threers web/build-site.sh         # → site/, served from a subdirectory
SKIP_BUILD=1 web/build-site.sh          # stage what is built already
```

`site/` is ready to upload as it is:

| Host | How |
|---|---|
| Vercel | Project root `site/`, no build command; `vercel.json` is in it |
| GitHub Pages | `.github/workflows/pages.yml` builds and publishes it — see below |
| Netlify, Cloudflare Pages | Publish directory `site/`; `_headers` is in it |
| nginx, Caddy, S3 + CloudFront | Upload `site/`; set the headers below yourself |

What the staging does to its copy (`web/` is not changed):

- **Content-hashed wasm.** `threers_bg.wasm` becomes `threers_bg.<hash>.wasm`,
  and every reference to it is rewritten — the default URL in the
  wasm-bindgen glue and explicit ones such as
  `initThreers('/web/pkg/threers_bg.wasm')`. A new build is a new file name,
  so the wasm can be cached for a year and never goes stale. The chunks of a
  split build (`threers_chunk_<name>_bg.wasm`, below) are hashed the same way.
- **Chunks**, when the wasm was built with `SPLIT=1` (`web/build-site.sh`
  does): the main module holds what every page needs, and the OpenSCAD
  evaluator, the node editor, the codecs, the WebGL2 backend and the rest
  are files of their own that a page loads when it first calls into them
  (`web/scripts/split-wasm.mjs` says what goes where and why). Serve them as
  the main module: `application/wasm`, cached for a year. Without WebGPU, a
  page fetches the WebGL2 chunks beside the main module.
- **Preload hints.** Most pages draw in a worker (`web/demo-host.js`; see
  [web.md](web.md), "Pages draw in a worker"). Such a page gets a
  `modulepreload` for `demo-host.js`. When the module it runs uses threers'
  own wasm, it also gets `<link rel="preload" as="fetch"
  type="application/wasm" crossorigin>` for that wasm. The preload fills the
  HTTP cache, and the worker's fetch finds the wasm there. The shim is not
  preloaded, because it is parsed in the worker and not on the page. The Rust
  apps that run their own wasm (`pkg-<app>`) get no wasm preload, so they
  never download threers' wasm for nothing. A page that loads the shim
  itself gets `modulepreload` for the shim and the glue, plus the wasm
  preload. Either way the wasm download starts with the HTML instead of
  after two module round trips, and the page's or the worker's own fetch
  reuses it (checked in Chrome: one request for the wasm, started by the
  preload).
- **Minified JavaScript**, with source maps beside it (esbuild, fetched through
  npx; `MINIFY=0` skips it). The shim goes from 0.70 MB to 0.37 MB, 0.09 MB
  over brotli.
- **Headers** for the hosts that take a file of them.
- **A size check**: it fails if any file is over 25 MB (`MAX_FILE_MB`),
  Cloudflare Pages' per-file limit and the tightest of the hosts above.
- **The site's layout.** The landing page (`web/index.html`) goes to `/` and
  the gallery (`web/examples/index.html`) to `/examples/`; their old addresses
  redirect. Every demo also gets a short address that forwards to it, query
  and hash kept: `/examples/jelly/?creature=bear`.
- **The docs as pages.** `docs/*.md` become `/docs/<name>.html`, grouped on an
  index at `/docs/` (`web/scripts/site-docs.mjs`, Markdown by marked, fetched
  once into `web/node_modules/.cache`). Links between guides stay on the site,
  links elsewhere in the repository go to GitHub, and the pictures a guide
  shows are copied beside it.
- **Search and link previews** (`web/scripts/site-seo.mjs`). Each demo page
  takes a description, a canonical address and an Open Graph / Twitter card
  from its card in the gallery, unless it has its own; the landing page's
  contributors come from GitHub's API (`GITHUB_TOKEN` when set,
  `CONTRIBUTORS=0` to skip; on any failure the page keeps its link to GitHub);
  and `sitemap.xml`, `robots.txt` and a 404 page are written. Absolute
  addresses use `SITE_URL`, by default `https://threers.dev` plus `BASE`.

Left out: `node_modules`, TypeScript sources and declarations, build scripts,
and the 6 GB of fetched Earth imagery (`web/assets/earth/`, whose `CREDITS` is
kept — host the tiles separately for the Earth demo). Pre-compressed copies are
left out too, because every host above compresses on the fly with brotli;
`PRECOMPRESS=1` writes `.br` and `.gz` beside each file for a server that
serves those (nginx `brotli_static` / `gzip_static`, Caddy `precompressed`).

## Media, previews and audits

- **Video cards.** The gallery plays a short clip of a demo over its card.
  The clips are captured from the live site on a machine with a GPU
  (`CLIPS_ONLY=1 node web/scripts/capture-thumbs.mjs`, needs ffmpeg) and kept
  out of the repository: `bash web/scripts/site-media.sh upload` puts them in a
  `site-media` release, and the Pages build fetches them from there
  (`site-media.sh fetch`). Without the release the cards stay pictures.
  `.github/workflows/thumbs.yml` does all of it each week on a self-hosted GPU
  runner, once the repository variable `THUMBS_RUNNER` names its label
  (`THUMBS_CHROME` for Chrome's path there), and opens a pull request with any
  thumbnails that changed.
- **Preview pictures.** The staging draws a 1200×630 JPEG per demo for link
  previews with headless Chrome (`web/scripts/site-cards.mjs`; `CHROME_PATH`,
  `CARDS=0` to skip), where the gallery's thumbnails are 480×300 WebP that some
  previews do not show.
- **Lighthouse.** The Pages build scores the landing page, the gallery, the
  docs and the changelog (`web/lighthouserc.json`) and puts the table in the
  run's summary. It reports; it does not block the deploy.

## Cloudflare in front

GitHub Pages serves every file with `cache-control: max-age=600` and gzip, so a
returning visitor checks the 3.6 MB wasm again every ten minutes, and a new one
downloads 4.5 MB of gzip where brotli would be 3.6. The staging's `_headers`
fixes both on Cloudflare Pages: a year's caching for the content-hashed wasm,
and brotli. To move:

1. Create a Cloudflare Pages project (direct upload), and in the repository set
   the variable `CLOUDFLARE_PROJECT` to its name and the secrets
   `CLOUDFLARE_API_TOKEN` (Pages: Edit) and `CLOUDFLARE_ACCOUNT_ID`. The Pages
   workflow then deploys the same `site/` there as well.
2. Add `threers.dev` as the project's custom domain, which moves its DNS to
   Cloudflare (or point a CNAME at `<project>.pages.dev`).
3. Check `curl -sI https://threers.dev/web/pkg/threers_bg.<hash>.wasm` shows
   `cache-control: public, max-age=31536000, immutable` and `content-encoding: br`,
   then remove the custom domain from GitHub Pages.

The build is the same either way, with an empty `BASE`.

## GitHub Pages

`.github/workflows/pages.yml` runs `web/build-site.sh` on every push to `main`
(and on demand, from the Actions tab) and deploys `site/`. Turn it on once:
Settings → Pages → Source **GitHub Actions**. The site is at
<https://threers.dev/>, the custom domain set there: the landing page
(`web/index.html`) at the root and the gallery (`web/examples/index.html`) at
<https://threers.dev/examples/>. The demos keep their paths under `/web/`.

A project site is served from `/threers/`, while the pages name each other
from the server root (`/web/pkg/threers.js`) as the dev server serves them.
The staging prefixes those URLs with `BASE`, and the workflow takes `BASE`
from `actions/configure-pages`: `/threers` for the project site, empty once a
custom domain is set. To move to a domain, set it under Settings → Pages
(GitHub adds the DNS check) and run the workflow again — nothing in the
repository changes.

The workflow stages with `STRICT=1`: a page that names a file the build did
not produce fails the deploy instead of going out broken. Only literal URLs
can be checked; one built at run time (`${ASSETS}/…`) is not.

The demos draw in workers on the hosted site too (`web/demo-host.js`). A
worker's `fetch` and `new Worker` resolve against the page's address, so
`BASE` reaches them as it reaches the page. They also work over plain http
and https, on WebGPU and on WebGL2. When the `site-media` release has the
WebGL2 shader recording (`threers_glsl.bin`, made by
`web/scripts/record-glsl.mjs`), the build fetches it with the clips and ships
it with the wasm, and WebGL2 pages skip naga at start-up. A page that cannot
draw in a worker is listed, with the reason, in
`web/scripts/check-workers.mjs`, which CI runs.

What the hosted gallery cannot do: the Earth demo's photographic maps are not
shipped (it falls back to its procedural ones), the parity compare has no
local results to show, `THREADS=1` builds need cross-origin isolation headers
Pages cannot send, and `connectome/` needs its own API server.

## The headers, and why

| Files | Header | Why |
|---|---|---|
| `*.wasm` | `Content-Type: application/wasm` | Without it the browser cannot compile while downloading (`WebAssembly.instantiateStreaming`); wasm-bindgen falls back to downloading everything first and logs a warning |
| `*.wasm` | `Cache-Control: public, max-age=31536000, immutable` | Safe only because the names are hashed |
| `*.js`, `*.html` | `Cache-Control: public, max-age=0, must-revalidate` | Unhashed names; a repeat visit costs a 304 per file, not a download |

GitHub Pages takes no headers. It serves `.wasm` as `application/wasm` and
caches everything for ten minutes, and with hashed wasm names that is still
correct — only the HTML and JS revalidate.

None of threers needs cross-origin isolation (`COOP`/`COEP`): it uses no
`SharedArrayBuffer`.

## Which wasm

Measured on 0.0.6, after `wasm-opt -Oz` (mini has grown since: see below):

| Build | Raw | Brotli | What is in it |
|---|---|---|---|
| `VARIANT=mini` | 2.53 MB | 0.86 MB | The renderer, scene graph, materials, loaders, animation and post-processing |
| `VARIANT=full` | 4.65 MB | 1.59 MB | Plus OpenSCAD and CSG, NURBS, codecs, planet, path tracer, fluid, USD |

Pick the smallest that has what the page uses. `WEBGL=1` adds the WebGL2
fallback for browsers without WebGPU, at a price: the GL backend brings glow and
naga's GLSL translator. Measured on 0.1.8 (`web/scripts/build-dual.sh`), mini is
5.35 MiB without it (1.73 MB brotli) and 7.03 MiB with it (2.26 MB brotli);
`wasm-opt -Oz` takes off about 4% raw and nothing after brotli. Earlier mini
builds were 1.64 and 5.41 MiB.

## From a package CDN

The npm package works straight from jsDelivr, unpkg or esm.sh. Their URLs
carry the version, so they are immutable already and cached as such:

```html
<link rel="modulepreload" href="https://cdn.jsdelivr.net/npm/threers@0.1.8/dist/mini/threejs-shim.js">
<link rel="preload" href="https://cdn.jsdelivr.net/npm/threers@0.1.8/dist/mini/pkg/threers_bg.wasm"
      as="fetch" type="application/wasm" crossorigin>
<script type="module">
  import THREE, { initThreers } from 'https://cdn.jsdelivr.net/npm/threers@0.1.8/dist/mini/index.js';
  await initThreers();
</script>
```

Pin the version — `threers@0.1.8`, not `threers` or a range — or the CDN
cannot cache the files for long and a release changes the page under you. The
package ships the plain `.wasm` only; the CDN compresses it.

## In your own bundle

Vite, webpack and esbuild copy `threers_bg.wasm` as an asset and give it a
hashed name themselves (it is referenced through `new URL(…, import.meta.url)`,
which all three understand). Serve their output with the headers above.

## Size in the repository

The repository keeps build output out: `web/pkg*/`, `site/`, the Python
extension module and the path tracer's autosave are ignored. Two of those were
committed before the ignore rules existed — untrack them once:

```bash
git rm --cached viewport_path_trace.rtfc crates/threers-py/python/threers/_native.abi3.so
```
