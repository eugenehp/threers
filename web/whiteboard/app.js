// The page's script, run by web/demo-host.js in a worker where the browser
// can draw in one (with `window` and `document` standing in for the page's),
// and on the page otherwise.
import { host } from "../demo-host.js";
import init, { Board, set_font, set_font_bold } from "../pkg-whiteboard/threers_whiteboard_web.js";

// The module's work, as an exported promise rather than top-level await
// (which Safari 14 cannot parse); web/demo-host.js waits on `ready`.
export const ready = (async () => {
  const KEY = "threers-whiteboard";
  const THEME = KEY + "-theme";
  const canvas = document.getElementById("board");
  const paperCanvas = document.getElementById("paper");
  const liveCanvas = document.getElementById("live");
  const liftCanvas = document.getElementById("lift");
  const status = document.getElementById("status");
  const opener = document.getElementById("open");
  const fontPicker = document.getElementById("font");
  const imagePicker = document.getElementById("image");
  const editor = document.getElementById("editor");
  const themeColor = document.querySelector("meta[name=theme-color]");

  await init();
  const sansFile = new Uint8Array(await (await fetch("../pkg-whiteboard/DejaVuSans.ttf")).arrayBuffer());
  set_font(sansFile);
  const sansBold = new Uint8Array(await (await fetch("../pkg-whiteboard/DejaVuSans-Bold.ttf")).arrayBuffer());
  set_font_bold(sansBold);

  function fit() {
    const dpr = window.devicePixelRatio || 1;
    for (const c of [canvas, paperCanvas, liveCanvas]) {
      c.width = Math.round(innerWidth * dpr);
      c.height = Math.round(innerHeight * dpr);
    }
    return dpr;
  }
  let dpr = fit();
  const board = new Board(paperCanvas, canvas, liveCanvas, liftCanvas, dpr, Math.random() * 2 ** 52,
                          localStorage.getItem(KEY));
  status.remove();
  // Its sans, for the exports to carry (they then match the screen).
  board.set_sans_file(sansFile, sansBold);

  // ?debug: what the page does with focus and touches, sent to the server
  // as requests its log shows (a phone has no console to look at).
  const DEBUG = new URLSearchParams(location.search).has("debug");
  const t0 = performance.now();
  function note(what) {
    if (!DEBUG) return;
    const at = document.activeElement ? document.activeElement.id || document.activeElement.tagName : "-";
    fetch(`./__log?${Math.round(performance.now() - t0)}ms ${what} [focus:${at}]`.replace(/ /g, "_"))
      .catch(() => {});
  }
  if (DEBUG) {
    for (const name of ["touchstart", "touchend", "pointerdown", "pointerup", "mousedown", "click"])
      canvas.addEventListener(name, (e) => note(`${name}${e.defaultPrevented ? "(prevented)" : ""}`), true);
    for (const name of ["focus", "blur"]) editor.addEventListener(name, () => note(`editor-${name}`));
    if (window.visualViewport)
      visualViewport.addEventListener("resize", () => note(`viewport-${Math.round(visualViewport.height)}`));
    note(`start ${navigator.userAgent}`);
  }

  // The theme: as picked (kept here), else as the system is.
  const darkQuery = matchMedia("(prefers-color-scheme: dark)");
  board.set_theme(localStorage.getItem(THEME) || "system");
  board.set_system_dark(darkQuery.matches);
  darkQuery.addEventListener("change", (e) => { board.set_system_dark(e.matches); redraw(); });
  let theme = board.theme(), paper = "";
  // Which forms Chinese characters take, as last picked.
  const HAN = KEY + "-han";
  if (localStorage.getItem(HAN)) board.set_han(localStorage.getItem(HAN));
  let han = board.han();
  // Snapping, as last left.
  const SNAP = KEY + "-snap";
  try {
    const snap = JSON.parse(localStorage.getItem(SNAP) || "{}");
    board.set_grid(!!snap.grid);
    board.set_snap_angles(!!snap.angles);
  } catch (_) {}
  let snapKey = "";

  // The board's other fonts, fetched the first time it sets text in one,
  // and each's italic only once some text in it is italic: open-licence
  // fonts from Google Fonts' repository and Katagami's (Round, Text and
  // Serif are some 7 MB each, all its scripts), not shipped here. Without
  // the network, those texts stay in sans.
  const GOOGLE = "https://raw.githubusercontent.com/google/fonts/main/ofl/";
  const KATAGAMI = "https://raw.githubusercontent.com/Kevin-Liu-01/Katagami/main/fonts/";
  const FACES = {
    serif: [GOOGLE + "lora/Lora%5Bwght%5D.ttf", GOOGLE + "lora/Lora-Italic%5Bwght%5D.ttf"],
    mono: [GOOGLE + "jetbrainsmono/JetBrainsMono%5Bwght%5D.ttf", GOOGLE + "jetbrainsmono/JetBrainsMono-Italic%5Bwght%5D.ttf"],
    hand: [GOOGLE + "caveat/Caveat%5Bwght%5D.ttf"],
    "katagami-sans": [KATAGAMI + "googlefonts/KatagamiSans%5Bwght%5D.ttf", KATAGAMI + "googlefonts/KatagamiSans-Italic%5Bwght%5D.ttf"],
    "katagami-round": [KATAGAMI + "round/KatagamiRound%5Bwght%5D.ttf", KATAGAMI + "round/KatagamiRound-Italic%5Bwght%5D.ttf"],
    "katagami-text": [KATAGAMI + "text/KatagamiText%5Bwght%5D.ttf", KATAGAMI + "text/KatagamiText-Italic%5Bwght%5D.ttf"],
    "katagami-serif": [KATAGAMI + "serif/KatagamiSerif%5Bwght%5D.ttf", KATAGAMI + "serif/KatagamiSerif-Italic%5Bwght%5D.ttf"],
    "katagami-mono": [KATAGAMI + "mono/KatagamiMono%5Bwght%5D.ttf", KATAGAMI + "mono/KatagamiMono-Italic%5Bwght%5D.ttf"],
  };
  const fetchedFaces = new Set(), fetchedItalics = new Set(), uprights = {};
  const fetchFont = (url) => fetch(url).then((r) => {
    if (!r.ok) throw new Error(`${r.status} ${url}`);
    return r.arrayBuffer();
  }).then((b) => new Uint8Array(b));
  // Katagami's CJK companions, fetched only for the scripts the board's
  // texts hold (6 to 13 MB each): Korean for Hangul, Japanese for kana,
  // and for Chinese characters the board's choice (the menu's).
  const CJK = {
    "cjk-sc": KATAGAMI + "cjk/KatagamiCJKSC%5Bwght%5D.ttf",
    "cjk-tc": KATAGAMI + "cjk/KatagamiCJKTC%5Bwght%5D.ttf",
    "cjk-jp": KATAGAMI + "cjk/KatagamiCJKJP%5Bwght%5D.ttf",
    "cjk-kr": KATAGAMI + "cjk/KatagamiCJKKR%5Bwght%5D.ttf",
  };
  const fetchedCjk = new Set();
  function fetchCjk() {
    for (const name of board.wanted_cjk()) {
      if (fetchedCjk.has(name) || !CJK[name]) continue;
      fetchedCjk.add(name);
      fetchFont(CJK[name]).then((bytes) => {
        board.set_cjk(name, bytes);
        redraw();
      }).catch((e) => console.warn(`the ${name} font: ${e}`));
    }
  }

  function fetchFaces() {
    fetchCjk();
    for (const family of board.wanted_faces()) {
      if (fetchedFaces.has(family) || !FACES[family]) continue;
      fetchedFaces.add(family);
      fetchFont(FACES[family][0]).then((upright) => {
        uprights[family] = upright;
        board.set_face(family, upright, undefined);
        redraw();
      }).catch((e) => console.warn(`the ${family} font: ${e}`));
    }
    for (const family of board.italic_families()) {
      if (fetchedItalics.has(family) || !uprights[family] || !FACES[family]?.[1]) continue;
      fetchedItalics.add(family);
      fetchFont(FACES[family][1]).then((italic) => {
        board.set_face(family, uprights[family], italic);
        redraw();
      }).catch((e) => console.warn(`the ${family} italic: ${e}`));
    }
  }

  // Fonts uploaded: kept in the browser (IndexedDB: a font is too big for
  // localStorage) by the name the board gives them, and given back to it
  // whenever the page opens.
  const fontStore = new Promise((resolve, reject) => {
    const req = indexedDB.open("threers-whiteboard-fonts", 1);
    req.onupgradeneeded = () => req.result.createObjectStore("fonts");
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
  function storeFont(name, bytes) {
    fontStore.then((db) => db.transaction("fonts", "readwrite").objectStore("fonts").put(bytes, name)).catch(() => {});
  }
  fontStore.then((db) => {
    const store = db.transaction("fonts").objectStore("fonts");
    const names = store.getAllKeys(), fonts = store.getAll();
    fonts.onsuccess = () => {
      names.result.forEach((name, i) => {
        try { board.add_font(`${name}.ttf`, new Uint8Array(fonts.result[i]), false); } catch (_) {}
      });
      redraw();
    };
  }).catch(() => {});
  function pickFont() {
    fontPicker.value = "";
    fontPicker.click();
  }
  fontPicker.addEventListener("change", async () => {
    const file = fontPicker.files[0];
    if (!file) return;
    const bytes = new Uint8Array(await file.arrayBuffer());
    try {
      const name = board.add_font(file.name, bytes, true);
      storeFont(name, bytes);
    } catch (e) {
      alert(e);
    }
    redraw();
  });

  // Drawn on the next animation frame after something changed, and again
  // when the board says it will look different (a caret's blink).
  const start = performance.now();
  let queued = false, timer = 0, saved = board.generation();
  function frame() {
    queued = false;
    // A drag on layers: only the arrows that follow it are drawn.
    if (lifted) { board.render_live(); return; }
    board.render((performance.now() - start) / 1000);
    fetchFaces();
    canvas.style.cursor = board.cursor();
    for (let d; (d = board.take_download()); ) download(d[0], d[1]);
    if (board.generation() !== saved) {
      saved = board.generation();
      try { localStorage.setItem(KEY, board.board_text()); } catch (_) {}
    }
    const snapNow = JSON.stringify({ grid: board.grid(), angles: board.snap_angles() });
    if (snapNow !== snapKey) {
      snapKey = snapNow;
      try { localStorage.setItem(SNAP, snapNow); } catch (_) {}
    }
    if (board.han() !== han) {
      han = board.han();
      try { localStorage.setItem(HAN, han); } catch (_) {}
    }
    if (board.theme() !== theme) {
      theme = board.theme();
      try { localStorage.setItem(THEME, theme); } catch (_) {}
    }
    if (board.paper() !== paper) {
      paper = board.paper();
      document.documentElement.style.background = document.body.style.background = paper;
      themeColor.content = paper;
    }
    clearTimeout(timer);
    const after = board.redraw_after();
    if (after !== undefined) timer = setTimeout(redraw, after * 1000);
  }
  function redraw() {
    if (!queued) { queued = true; requestAnimationFrame(frame); }
  }

  // saved by the page (host.download): this may run in a worker
  const download = (name, bytes) => host.download(new Blob([bytes]), name);

  async function open(file) {
    try {
      board.load(file.name, new Uint8Array(await file.arrayBuffer()));
    } catch (e) {
      alert(`${file.name}: ${e}`);
    }
    redraw();
  }
  function pickFile() {
    opener.value = "";
    opener.click();
  }
  opener.addEventListener("change", () => opener.files[0] && open(opener.files[0]));

  // Pictures: dropped, pasted or picked. A board (its file, or a PNG, SVG
  // or PDF it exported) opens instead; a PNG or a JPEG goes on as it is;
  // anything else the browser can show (WebP, GIF, HEIC…), or anything
  // larger than 2048 pixels, is drawn on a canvas and kept as a PNG (or a
  // JPEG, from one) first.
  async function picture(file) {
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (board.is_board_file(file.name, bytes)) return { bytes, board: true };
    const plain = file.type === "image/png" || file.type === "image/jpeg";
    const bitmap = await createImageBitmap(file).catch(() => null);
    if (!bitmap) return { bytes, board: false };
    const largest = Math.max(bitmap.width, bitmap.height);
    if (plain && largest <= 2048) return { bytes, board: false };
    const k = Math.min(1, 2048 / largest);
    const c = document.createElement("canvas");
    c.width = Math.max(1, Math.round(bitmap.width * k));
    c.height = Math.max(1, Math.round(bitmap.height * k));
    c.getContext("2d").drawImage(bitmap, 0, 0, c.width, c.height);
    const type = file.type === "image/jpeg" ? "image/jpeg" : "image/png";
    const blob = await new Promise((done) => c.toBlob(done, type, 0.9));
    return { bytes: new Uint8Array(await blob.arrayBuffer()), board: false };
  }
  async function place(files, x, y) {
    let k = 0;
    for (const file of files) {
      try {
        const { bytes } = await picture(file);
        // (several fanned out from where they were dropped)
        board.drop_file(file.name, bytes, x < 0 ? x : x + 30 * dpr * k, y < 0 ? y : y + 30 * dpr * k);
        k++;
      } catch (e) {
        alert(e);
      }
    }
    redraw();
  }
  function pickImage() {
    imagePicker.value = "";
    imagePicker.click();
  }
  imagePicker.addEventListener("change", () => place([...imagePicker.files], -1, -1));
  for (const target of [canvas, document.body]) {
    target.addEventListener("dragover", (e) => {
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
    });
  }
  canvas.addEventListener("drop", (e) => {
    e.preventDefault();
    if (e.dataTransfer.files.length) place([...e.dataTransfer.files], e.clientX * dpr, e.clientY * dpr);
  });
  // The board's own copy, cut and paste, by the browser's (not while text
  // is typed, where they are the text's): the selection as a board's text,
  // which any board takes back; a picture pasted goes on as one, other
  // text as a text.
  for (const name of ["copy", "cut"]) {
    document.addEventListener(name, (e) => {
      if (document.activeElement === editor) return;
      const text = board.copy_selection(name === "cut");
      if (text === undefined) return;
      e.clipboardData.setData("text/plain", text);
      e.preventDefault();
      redraw();
    });
  }
  document.addEventListener("paste", (e) => {
    if (document.activeElement === editor) return;
    const files = [...(e.clipboardData?.items || [])].filter((i) => i.kind === "file" && i.type.startsWith("image/"))
      .map((i) => i.getAsFile()).filter(Boolean);
    e.preventDefault();
    if (files.length) {
      place(files, -1, -1);
      return;
    }
    const text = e.clipboardData?.getData("text/plain");
    if (text && board.paste_text(text, -1, -1)) redraw();
  });

  // Typing goes through a text field the page keeps invisible, so a
  // phone shows its keyboard and input methods work: the field holds the
  // text being typed and its selection, the board takes them back whole on
  // every change, and draws the caret, the selection, a finger's handles
  // and the edit menu itself (threers-ui's editing). As web/ui-demo does,
  // after iOS's rules:
  // - the keyboard comes up only for focus given while a touch's end (or
  //   a click) is handled: never from a later frame or a touch's start;
  // - the field lies over the text being typed, so taps there land on it:
  //   iOS, while a field has focus, gives the focus (and the keyboard) up
  //   for a double tap on anything that isn't one;
  // - and it is not moved or restyled while it has focus, which also
  //   costs the focus.
  let composing = false;
  // Lay the field over the text, unless it has focus.
  function cover() {
    if (document.activeElement === editor) return;
    const b = board.editing_box();
    if (b.length !== 4) {
      Object.assign(editor.style, { left: "0px", top: "0px", width: "1px", height: "1px", pointerEvents: "none" });
      return;
    }
    Object.assign(editor.style, {
      left: `${b[0] / dpr}px`, top: `${b[1] / dpr}px`, width: `${b[2] / dpr}px`, height: `${b[3] / dpr}px`,
      pointerEvents: "auto",
    });
  }
  // The field as the board has it: its text and selection; with `focus`,
  // focused too (from the event handling a touch's end or a click).
  function syncEditor(focus = true) {
    const text = board.editing_text();
    if (text === undefined) {
      if (document.activeElement === editor) editor.blur();
      cover();
      return;
    }
    if (composing) return;
    cover();
    if (editor.value !== text) editor.value = text;
    if (focus && document.activeElement !== editor) {
      editor.focus({ preventScroll: true });
      note(`focus() -> ${document.activeElement === editor}`);
    }
    const [a, c] = [board.editing_anchor(), board.editing_caret()];
    const [lo, hi, dir] = a <= c ? [a, c, "forward"] : [c, a, "backward"];
    if (editor.selectionStart !== lo || editor.selectionEnd !== hi || (lo !== hi && editor.selectionDirection !== dir))
      editor.setSelectionRange(lo, hi, dir);
  }
  function fromEditor() {
    if (board.editing_text() === undefined) return;
    const back = editor.selectionDirection === "backward";
    const [lo, hi] = [editor.selectionStart, editor.selectionEnd];
    board.set_editing_text(editor.value, back ? hi : lo, back ? lo : hi);
    redraw();
  }
  editor.addEventListener("compositionstart", () => { composing = true; });
  editor.addEventListener("compositionend", () => { composing = false; fromEditor(); syncEditor(); });
  editor.addEventListener("input", () => { fromEditor(); if (!composing) syncEditor(); });
  document.addEventListener("selectionchange", () => {
    if (document.activeElement === editor && !composing) fromEditor();
  });
  editor.addEventListener("keydown", (e) => {
    const cmd = e.metaKey || e.ctrlKey;
    // The board's keys: done, and up and down its own lines (the field
    // wraps differently). The rest, typing and the clipboard included,
    // are the field's.
    const ours = e.key === "Escape" || e.key === "Tab" || (e.key === "Enter" && cmd)
      || ((e.key === "ArrowUp" || e.key === "ArrowDown") && !cmd);
    if (!ours) return;
    e.preventDefault();
    board.set_now(seconds());
    board.key(e.key === "Tab" ? "Escape" : e.key, undefined, e.shiftKey, e.ctrlKey, e.altKey, e.metaKey);
    syncEditor();
    redraw();
  });
  // A keyboard put away with its own button ends the typing.
  editor.addEventListener("blur", () => {
    setTimeout(() => {
      if (document.activeElement === editor || board.editing_text() === undefined) return;
      board.key("Escape", undefined, false, false, false, false);
      syncEditor();
      redraw();
    }, 0);
  });
  // The board can't be focused, and a mouse-down on it does nothing by
  // default: on iOS a tap is followed a moment later by a made-up
  // mouse-down, whose default took the focus from the text field and put
  // the keyboard away as soon as a double tap had brought it up. (Nothing
  // in the touch itself is cancelled: iOS then shows no keyboard at all.)
  canvas.addEventListener("mousedown", (e) => e.preventDefault());
  // The keyboard comes up for focus given as a touch ends.
  canvas.addEventListener("touchend", () => syncEditor());
  // On the field once it has focus, touches are the board's (its caret,
  // handles and menu), not the browser's: nothing of iOS's own selecting.
  for (const name of ["touchstart", "touchmove"])
    editor.addEventListener(name, (e) => { if (document.activeElement === editor && e.cancelable) e.preventDefault(); },
                            { passive: false });
  editor.addEventListener("touchend", (e) => {
    if (document.activeElement === editor && e.cancelable) e.preventDefault();
    syncEditor();
  }, { passive: false });
  editor.addEventListener("mousedown", (e) => { if (document.activeElement === editor) e.preventDefault(); });
  // What the board cut or copied, onto the clipboard; a paste, from it.
  // (In the handling of the press, where a browser allows both.)
  function clipboard() {
    const copied = board.take_clipboard();
    if (copied !== undefined) {
      host.copyText(copied).catch(() => {});
      editor.value = board.editing_text() ?? editor.value;
    }
    if (board.take_paste_request()) {
      host.readText().then((text) => {
        board.paste(text);
        syncEditor(false);
        redraw();
      }).catch(() => {});
    }
  }
  const seconds = () => (performance.now() - start) / 1000;

  // Pointer input in device pixels, with clicks counted as the native
  // window counts them: within 400 ms and a few pixels of the last (a
  // finger gets longer and further).
  // (From the window's corner, where the canvas is: events on the text
  // field over it count the same.)
  const px = (e) => [e.clientX * dpr, e.clientY * dpr];
  let last = { t: 0, x: 0, y: 0, n: 0 };

  // Fingers: one draws, as the mouse does; a second calls that off and the
  // two pan and pinch the board, and let go moving, it glides to a stop.
  // While they do, the board's canvas is only moved and scaled by a CSS
  // transform (the compositor's work, every frame at no cost), and drawn
  // again at the new view when the gesture is over.
  const fingers = new Map();
  // `blocked`: a pinch ended with a finger still down, which draws nothing
  // until every finger is up.
  // `pan`: one finger (or the mouse) dragging the view with the hand tool,
  // moved by the same transform as two fingers.
  let primary = null, pinch = null, pan = null, blocked = false, glide = 0, moved = null;
  function centroid() {
    const ps = [...fingers.values()].slice(0, 2);
    return { x: (ps[0][0] + ps[1][0]) / 2, y: (ps[0][1] + ps[1][1]) / 2,
             d: Math.hypot(ps[0][0] - ps[1][0], ps[0][1] - ps[1][1]) };
  }
  // The board moved by `m.t` (device pixels) and scaled by `m.s` about the
  // canvas's corner, from the view `m.view`.
  function show(m) {
    paperCanvas.style.transform = `translate(${m.tx / dpr}px, ${m.ty / dpr}px) scale(${m.s})`;
  }
  function commit() {
    if (!moved) return;
    const [x, y, zoom] = moved.view, k = moved.s * zoom * dpr;
    board.set_view(x - moved.tx / k, y - moved.ty / k, zoom * moved.s);
    moved = null;
    paperCanvas.style.transform = "";
    // Drawn now, so the transform and the new drawing reach the screen together.
    queued = true;
    frame();
  }
  // Dragging the selection: lifted onto a canvas of its own on the first
  // move, which a transform then moves; put back down when let go.
  let lifted = null;
  function liftSelection() {
    const [x, y] = board.lift();
    lifted = { x, y };
    Object.assign(liftCanvas.style, {
      left: `${x / dpr}px`, top: `${y / dpr}px`, transform: "",
      width: `${liftCanvas.width / dpr}px`, height: `${liftCanvas.height / dpr}px`, display: "block",
    });
  }
  function dropSelection() {
    if (!lifted) return;
    lifted = null;
    board.drop_layer();
    liftCanvas.style.display = "none";
  }

  function stopGlide() {
    if (glide) { cancelAnimationFrame(glide); glide = 0; }
    commit();
  }
  function startGlide(vx, vy) {
    // No faster than a hard flick (8 CSS pixels a millisecond), then iOS's
    // scroll deceleration: the speed falls to 0.998 of itself each ms.
    const top = 8 * dpr, speed = Math.hypot(vx, vy);
    if (speed > top) { vx *= top / speed; vy *= top / speed; }
    let t = performance.now();
    const step = (now) => {
      const dt = Math.min(now - t, 50);
      t = now;
      moved.tx += vx * dt;
      moved.ty += vy * dt;
      show(moved);
      const k = Math.pow(0.998, dt);
      vx *= k; vy *= k;
      if (Math.hypot(vx, vy) * 1000 / dpr > 20) glide = requestAnimationFrame(step);
      else { glide = 0; commit(); }
    };
    glide = requestAnimationFrame(step);
  }

  // On the canvas, and on the text field where it lies over the text.
  function down(e) {
    if (e.button !== 0) return;
    // Focus is kept by hand: no mouse-down that would take it from the text field.
    e.preventDefault();
    stopGlide();
    e.currentTarget.setPointerCapture(e.pointerId);
    const touch = e.pointerType !== "mouse";
    if (touch) {
      fingers.set(e.pointerId, px(e));
      if (fingers.size === 2) {
        if (pan) { pan = null; commit(); }
        else if (primary !== null) { board.cancel(); dropSelection(); queued = true; frame(); }
        primary = null;
        const c = centroid();
        pinch = { start: c, last: c, t: e.timeStamp, vx: 0, vy: 0 };
        moved = { view: board.view(), s: 1, tx: 0, ty: 0 };
        return;
      }
      if (fingers.size > 2 || pinch || blocked) return;
    }
    primary = e.pointerId;
    const [x, y] = px(e);
    const [ms, reach] = touch ? [500, 24] : [400, 6];
    const near = e.timeStamp - last.t < ms && Math.hypot(x - last.x, y - last.y) < reach * dpr;
    last = { t: e.timeStamp, x, y, n: near ? last.n + 1 : 1 };
    board.set_touch(touch);
    board.set_now(seconds());
    board.pointer_down(x, y, last.n, e.shiftKey, e.ctrlKey, e.altKey, e.metaKey);
    if (board.panning()) {
      // The hand tool: the page pans, by a transform, as for two fingers.
      board.cancel();
      pan = { x, y, last: [x, y], t: e.timeStamp, vx: 0, vy: 0 };
      moved = { view: board.view(), s: 1, tx: 0, ty: 0 };
      return;
    }
    // A finger's keyboard waits for the touch to end.
    syncEditor(!touch);
    redraw();
  }
  function move(e) {
    if (fingers.has(e.pointerId)) fingers.set(e.pointerId, px(e));
    if (pinch && fingers.size >= 2) {
      const c = centroid(), p0 = pinch.start, zoom = moved.view[2];
      // The zoom kept inside the board's own limits.
      const s = p0.d > 0 && c.d > 0 ? Math.min(Math.max(zoom * c.d / p0.d, 0.1), 8) / zoom : 1;
      Object.assign(moved, { s, tx: c.x - p0.x * s, ty: c.y - p0.y * s });
      show(moved);
      // Velocity in device pixels a millisecond, smoothed over the last few moves.
      const dt = Math.max(e.timeStamp - pinch.t, 1);
      const [dx, dy] = [c.x - pinch.last.x, c.y - pinch.last.y];
      Object.assign(pinch, { last: c, t: e.timeStamp,
                             vx: 0.6 * dx / dt + 0.4 * pinch.vx, vy: 0.6 * dy / dt + 0.4 * pinch.vy });
      return;
    }
    if (pan && e.pointerId === primary) {
      const [x, y] = px(e);
      Object.assign(moved, { tx: x - pan.x, ty: y - pan.y });
      show(moved);
      const dt = Math.max(e.timeStamp - pan.t, 1);
      const [dx, dy] = [x - pan.last[0], y - pan.last[1]];
      Object.assign(pan, { last: [x, y], t: e.timeStamp,
                           vx: 0.6 * dx / dt + 0.4 * pan.vx, vy: 0.6 * dy / dt + 0.4 * pan.vy });
      return;
    }
    if (e.pointerType !== "mouse" && (blocked || e.pointerId !== primary)) return;
    // Lifted before it first moves, so the board is drawn without it where it was.
    if (!lifted && board.moving()) liftSelection();
    board.set_now(seconds());
    board.pointer_move(...px(e));
    if (lifted) {
      const [dx, dy] = board.lift_offset();
      liftCanvas.style.transform = `translate(${dx / dpr}px, ${dy / dpr}px)`;
      redraw();
      return;
    }
    redraw();
  }
  function lift(e) {
    fingers.delete(e.pointerId);
    if (pinch) {
      if (fingers.size < 2) {
        // Let go moving: glide on. Held still a moment first: stop.
        if (e.timeStamp - pinch.t < 80) startGlide(pinch.vx, pinch.vy);
        else commit();
        pinch = null;
        blocked = fingers.size > 0;
      }
      return;
    }
    if (blocked) {
      blocked = fingers.size > 0;
      return;
    }
    if (e.pointerId !== primary) return;
    primary = null;
    if (pan) {
      if (e.timeStamp - pan.t < 80) startGlide(pan.vx, pan.vy);
      else commit();
      pan = null;
      return;
    }
    board.set_now(seconds());
    board.pointer_up(...px(e));
    dropSelection();
    // A browser shows a file picker only from a press let go.
    if (board.take_open_request()) pickFile();
    if (board.take_font_request()) pickFont();
    if (board.take_image_request()) pickImage();
    clipboard();
    syncEditor(e.pointerType === "mouse");
    redraw();
  }
  for (const surface of [canvas, editor]) {
    surface.addEventListener("pointerdown", down);
    surface.addEventListener("pointermove", move);
    surface.addEventListener("pointerup", lift);
    surface.addEventListener("pointercancel", lift);
  }
  // Safari's own pinch would zoom the page.
  for (const name of ["gesturestart", "gesturechange"]) document.addEventListener(name, (e) => e.preventDefault());

  // A trackpad pinch arrives as a wheel with ctrlKey; so does ctrl+wheel.
  canvas.addEventListener("wheel", (e) => {
    e.preventDefault();
    stopGlide();
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? innerHeight : 1;
    const [dx, dy] = [e.deltaX * unit * dpr, e.deltaY * unit * dpr];
    if (e.ctrlKey || e.metaKey) board.pinch(Math.exp(-dy * 0.01 / dpr), ...px(e));
    else board.wheel(dx, dy);
    redraw();
  }, { passive: false });

  // Keys the board answers to are kept from the browser (⌘S saving the
  // page, ⌘D bookmarking it, Backspace going back).
  const OURS = new Set(["z", "y", "s", "e", "a", "d", "0", "=", "+", "-", "o"]);
  document.addEventListener("keydown", (e) => {
    // The text field and the file picker take their own keys.
    if (e.target === editor || e.target === opener) return;
    stopGlide();
    const cmd = e.metaKey || e.ctrlKey;
    if (cmd && e.key.toLowerCase() === "o" && !board.editing()) {
      e.preventDefault();
      pickFile();
      return;
    }
    if (cmd && !OURS.has(e.key.toLowerCase())) return;
    if (!cmd && /^F\d+$/.test(e.key)) return;
    e.preventDefault();
    const text = e.key.length === 1 || [...e.key].length === 1 ? e.key : undefined;
    board.key(e.key, text, e.shiftKey, e.ctrlKey, e.altKey, e.metaKey);
    syncEditor();
    redraw();
  });

  window.addEventListener("resize", () => {
    stopGlide();
    dropSelection();
    dpr = fit();
    board.resize(canvas.width, canvas.height, dpr);
    redraw();
  });

  window.board = board;
  redraw();
})();
