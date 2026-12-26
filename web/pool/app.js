// The page's script, run by web/demo-host.js in a worker where the browser
// can draw in one (with `window` and `document` standing in for the page's),
// and on the page otherwise.
    import init, { start } from "../pkg-pool/threers_pool.js";

    const status = document.getElementById("status");
    try {
      await init();
      const backend = await start(document.getElementById("table"), "../pkg-pool/");
      document.title = `threers — pool (${backend})`;
      status.hidden = true;
    } catch (e) {
      status.textContent = "The table could not start: " + (e?.message ?? e);
      console.error(e);
    }
  