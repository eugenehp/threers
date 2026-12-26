// The motion reel, played live: crates/threers-motion-reel posed and drawn
// for each animation frame's time, looping, with the soundtrack it mixed
// played by Web Audio from the same place when sound is on.

import init, { Player, set_fonts } from '../pkg-motion-reel/threers_motion_reel.js';
import { host } from '../demo-host.js';

// The module's work, as an exported promise rather than top-level await
// (which Safari 14 cannot parse); web/demo-host.js waits on `ready`.
export const ready = (async () => {
  const $ = (id) => document.getElementById(id);
  const status = $('status');
  const canvas = $('c');

  try {
      await init();
      const font = (name) => fetch(`../pkg-motion-reel/${name}`)
          .then((r) => { if (!r.ok) throw new Error(`${name}: ${r.status}`); return r.arrayBuffer(); })
          .then((b) => new Uint8Array(b));
      const [regular, bold] = await Promise.all([font('DejaVuSans.ttf'), font('DejaVuSans-Bold.ttf')]);
      set_fonts(regular, bold);
      status.textContent = 'building the reel…';
      const webgpu = !new URLSearchParams(location.search).has('webgl');
      // The canvas's backing size: its width on screen in device pixels, 16:9.
      const fit = () => {
          const w = Math.max(1, Math.round(canvas.clientWidth * devicePixelRatio));
          canvas.width = w;
          canvas.height = Math.round(w * 9 / 16);
      };
      fit();
      const player = await Player.open(canvas, webgpu);
      run(player);
  } catch (e) {
      status.textContent = 'could not start';
      $('err').textContent = String(e?.stack ?? e);
      console.error(e);
  }

  function run(player) {
      const duration = Player.duration();
      const seek = $('seek');
      seek.max = String(duration);
      let playing = true;
      // Reel time `t` was shown at page time `since` (ms).
      let t = 0;
      let since = performance.now();
      let audio = null; // { ctx, buffer, source }
      let frames = 0;
      let fpsSince = since;
      let fps = 0;

      // Played on the page (host.sound): this may run in a worker, which has
      // no Web Audio.
      const stopSound = () => audio?.stop();
      const startSound = () => {
          stopSound();
          if (!audio || !playing) return;
          audio.play(t);
      };
      const now = () => (playing ? t + (performance.now() - since) / 1000 : t);
      // Jumps to reel time `to`, keeping the sound with it.
      const jump = (to) => {
          t = to;
          since = performance.now();
          startSound();
      };

      $('play').disabled = false;
      $('sound').disabled = false;
      $('play').onclick = () => {
          t = now();
          since = performance.now();
          playing = !playing;
          $('play').textContent = playing ? 'Pause' : 'Play';
          if (playing) startSound(); else stopSound();
      };
      $('sound').onclick = async () => {
          if (audio) {
              audio.close();
              audio = null;
              $('sound').textContent = 'Sound on';
              return;
          }
          const channels = Array.from({ length: player.channels() }, (_, c) => player.channel(c));
          audio = host.sound(channels, player.sample_rate());
          $('sound').textContent = 'Sound off';
          jump(now());
      };
      // Not moved under the pointer while it drags.
      let scrubbing = false;
      seek.onpointerdown = () => { scrubbing = true; };
      seek.onpointerup = seek.onpointercancel = () => { scrubbing = false; };
      seek.oninput = () => jump(Number(seek.value));
      addEventListener('resize', () => {
          const w = Math.max(1, Math.round(canvas.clientWidth * devicePixelRatio));
          if (w !== canvas.width) {
              canvas.width = w;
              canvas.height = Math.round(w * 9 / 16);
          }
      });

      const frame = () => {
          let at = now();
          if (at >= duration) {
              // Round again, the sound from its start.
              jump(at % duration);
              at = t;
          }
          player.draw(at);
          if (!scrubbing) seek.value = String(at);
          $('time').textContent = `${at.toFixed(2)} s`;
          frames++;
          const ms = performance.now();
          if (ms - fpsSince > 1000) {
              fps = (frames * 1000) / (ms - fpsSince);
              frames = 0;
              fpsSince = ms;
          }
          status.textContent = `${player.backend()} · ${canvas.width}×${canvas.height} · ${fps.toFixed(0)} fps`;
          requestAnimationFrame(frame);
      };
      requestAnimationFrame(frame);
  }
})();
