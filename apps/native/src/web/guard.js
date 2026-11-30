// The secret fields of a page: a password, a card's number, name, date or code, or a one-time code, as the Browser's
// agent helper names them (`secret` in plugins/browser/rust/src/agent_js.rs). Run by Wings itself in a world of its own
// (`wings-guard`), which the page's scripts and the plugin's can't reach: as a check right before an agent's script or a
// picture (`guard::CHECK`), and in every frame as it loads and while it changes (`watch.js`), in WebKit and Chromium.

// The fields seen as passwords in this frame: one the page then shows as plain text (Show password) still holds one.
globalThis.wingsPasswords ??= new WeakSet();

function wingsSecret(e) {
  // A frame's own watch saw its fields first, in the same world.
  const seen = e.ownerDocument?.defaultView?.wingsPasswords ?? globalThis.wingsPasswords;
  if (e.type === "password") seen.add(e);
  return seen.has(e) || /(^|\s)(cc-|one-time-code|current-password|new-password)/.test(e.getAttribute("autocomplete") || "");
}

// Whether `root` (a document, an element or a shadow root) holds one, filled or not, and where each shows in the
// viewport, in CSS pixels: over the frames of its origin a script of it can reach, and their open shadow roots. A frame
// of another origin can't be looked into: it is listed apart (`foreign`), to paint over whole when one of those frames
// said it holds one. Past the deepest it looks, a shadow root or frame counts as holding one, painted whole. So is a frame
// that holds one and shows its document elsewhere than in its corner, at its own size (a padding, a zoom, a transform).
function wingsScan(root, deep = 0) {
  let found = false;
  const rects = [];
  const foreign = [];
  const box = (r, dx, dy) => [r.left + dx, r.top + dy, r.width, r.height];
  const plain = (e, r, inner) =>
    Math.abs(r.width - e.offsetWidth) < 1 && Math.abs(r.height - e.offsetHeight) < 1 && Math.abs(inner.defaultView?.innerWidth - e.clientWidth) <= 1;
  const scan = (root, dx, dy, depth) => {
    for (const e of root.querySelectorAll("input, textarea, select")) {
      if (!wingsSecret(e)) continue;
      found = true;
      for (const r of e.getClientRects()) {
        if (r.width > 0 && r.height > 0) rects.push(box(r, dx, dy));
      }
    }
    for (const e of root.querySelectorAll("*")) {
      const frame = /^(IFRAME|FRAME|OBJECT|EMBED)$/.test(e.tagName);
      if (!frame && !e.shadowRoot) continue;
      const r = e.getBoundingClientRect();
      if (depth >= 8) {
        found = true;
        rects.push(box(r, dx, dy));
        continue;
      }
      if (e.shadowRoot) scan(e.shadowRoot, dx, dy, depth + 1);
      if (!frame) continue;
      let inner = null;
      try {
        inner = e.contentDocument;
      } catch (_) {}
      if (!inner) {
        foreign.push(box(r, dx, dy));
      } else if (plain(e, r, inner)) {
        scan(inner, dx + r.left + e.clientLeft, dy + r.top + e.clientTop, depth + 1);
      } else {
        const inside = wingsScan(inner, depth + 1);
        if (inside.secret) {
          found = true;
          rects.push(box(r, dx, dy));
        }
        if (inside.foreign.length > 0) foreign.push(box(r, dx, dy));
      }
    }
  };
  scan(root, 0, 0, deep);
  // An element's own shadow root is none of its descendants': one added with a field already in it shows only here.
  if (root.shadowRoot) scan(root.shadowRoot, 0, 0, 1);
  return { secret: found, rects, foreign };
}
