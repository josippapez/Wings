//! The small JavaScript helper the agent tools run in the page, with `eval` in its isolated world (the world shares the DOM but
//! not the page's globals, so a site can't see it or change it). It lives on `window.__wingsAgent` for as long as the page
//! does, so each call sends it again but builds it once. Refs like `e12` are kept in a map of `WeakRef`s, so a page that
//! drops an element doesn't leak it, and a ref to one that is gone says to take a new snapshot.

use serde_json::Value;

/// The most characters a snapshot's outline holds; the rest is cut and says so.
pub const SNAPSHOT_MAX: usize = 12_000;

/// Builds `window.__wingsAgent` once and leaves it in `w`. One an older plugin left in the page is built again (`V`).
const HELPER: &str = r#"var w = window.__wingsAgent && window.__wingsAgent.v === V ? window.__wingsAgent : (window.__wingsAgent = (function () {
  var ids = new WeakMap(), refs = {}, next = N + 1, last = null, moved = 0;
  var HIT = 'a[href],button,input:not([type=hidden]),select,textarea,summary,[onclick],[contenteditable=""],[contenteditable=true],[contenteditable=plaintext-only]' + 'button link checkbox radio tab menuitem menuitemcheckbox menuitemradio option switch textbox searchbox combobox slider spinbutton treeitem'.split(' ').map(function (r) { return ',[role=' + r + ']'; }).join('');
  var DEEPER = /^(section|nav|main|ul|ol|form|header|footer|aside|table|dialog)$/, INLINE = /^(b|i|em|strong|span|small|code|sub|sup|mark|abbr|time|br|u|s|q|cite|kbd|wbr)$/, PICKER = /^(file|color|date|datetime-local|month|week|time)$/;
  function tag(e) { return e.tagName.toLowerCase(); }
  function win(e) { return e.ownerDocument.defaultView; }
  function list(a) { return Array.prototype.slice.call(a); }
  function say(t, n) { return (t || '').replace(/\s+/g, ' ').trim().slice(0, n || 100); }
  function ref(e) { var id = ids.get(e); if (!id) { id = 'e' + next++; ids.set(e, id); refs[id] = new WeakRef(e); } return id; }
  function get(id) {
    var r = refs[id], e = r && r.deref();
    if (!e || !e.isConnected || !win(e)) throw new Error('Ref ' + id + ' is stale or unknown because the page changed. Take a new snapshot and use its refs.');
    return e;
  }
  // The document of a frame of the page's own site: none of another site's, which no tool reads or acts in.
  function inner(f) { try { return /^i?frame$/i.test(f.tagName) ? f.contentDocument : null; } catch (x) { return null; } }
  // A password the page shows as text (Show password) is one still: seen as one before, or named so.
  var passwords = new WeakSet();
  function secret(e) {
    if (e.type === 'password') passwords.add(e);
    return passwords.has(e) || /(^|\s)(cc-|one-time-code|current-password|new-password)/.test(e.getAttribute('autocomplete') || '') || (e.tagName === 'INPUT' && /^(text|tel|number)$/.test(e.type) && /passw|passcode|passphrase|pwd|\bcvc|\bcvv|\botp\b|security.?code/i.test([e.name, e.id, e.placeholder, e.getAttribute('aria-label')].join(' ')));
  }
  function off(e) { return e.matches(':disabled') || !!e.closest('[aria-disabled=true]'); }
  function shown(e, st) { return st.display !== 'none' && st.visibility === 'visible' && (st.display === 'contents' || !e.checkVisibility || e.checkVisibility()); }
  // A select that shows its options in the system's menu, over whatever app is in front.
  function menu(e) { return !!e && e.tagName === 'SELECT' && !e.multiple && e.size < 2; }
  function role(e) {
    var r = (e.getAttribute('role') || '').split(' ')[0], t = tag(e), y = e.type;
    if (r && !/^(none|presentation)$/.test(r)) return r;
    if (t === 'a') return 'link';
    if (t === 'button' || t === 'summary') return 'button';
    if (t === 'select') return menu(e) ? 'combobox' : 'listbox';
    if (t === 'input') return /^(checkbox|radio|search)$/.test(y) || PICKER.test(y) ? y : /^(button|submit|reset|image)$/.test(y) ? 'button' : { range: 'slider', number: 'spinbutton' }[y] || 'textbox';
    return t === 'textarea' || e.isContentEditable ? 'textbox' : 'clickable';
  }
  function labelled(l, e) { return l.contains(e) ? list(l.childNodes).map(function (n) { return n.contains(e) ? '' : n.textContent; }).join(' ') : l.innerText; }
  function name(e) {
    var root = e.getRootNode(), by = (e.getAttribute('aria-labelledby') || '').split(/\s+/).map(function (i) { var l = i && root.getElementById && root.getElementById(i); return l ? l.textContent : ''; }).join(' ').trim();
    var l = e.labels && e.labels[0], field = /^(input|select|textarea)$/.test(tag(e)) || e.isContentEditable, pic = e.querySelector('[aria-label],img[alt],svg title');
    return say(by || e.getAttribute('aria-label') || (l && labelled(l, e)) || e.placeholder || e.alt || (/^(button|submit|reset)$/.test(e.type) ? e.value : '') || (field ? '' : e.innerText || e.textContent) || e.title || (pic ? pic.getAttribute('aria-label') || pic.alt || pic.textContent : ''), 80);
  }
  function texts(o) { return Array.prototype.map.call(o, function (x) { return '"' + x.text.slice(0, 100) + '"'; }); }
  // With refs to click, as the system's menu has none of them in the page.
  function options(e) { var n = e.options.length - 20, o = list(e.options).slice(0, 20); return texts(o).map(function (t, i) { return '[' + ref(o[i]) + '] ' + t; }).join(', ') + (n > 0 ? ' and ' + n + ' more' : ''); }
  function value(e, r) {
    if (tag(e) === 'select') return (secret(e) ? ' value=(hidden)' : ' value=' + (texts(e.selectedOptions).join(', ') || 'none')) + ' options: ' + options(e);
    if (e.isContentEditable) return e.innerText.trim() ? ' value="' + say(e.innerText, 200) + '"' : '';
    if (!/^(textbox|combobox|search|searchbox|slider|spinbutton|date|datetime-local|month|week|time|color)$/.test(r) || !e.value) return '';
    return secret(e) ? ' value=(hidden)' : ' value="' + String(e.value).slice(0, 100) + '"';
  }
  function states(e) {
    var a = function (n) { return e.getAttribute('aria-' + n); }, s = '';
    var on = /^(checkbox|radio)$/.test(e.type) ? (e.indeterminate ? 'mixed' : String(e.checked)) : a('checked'), open = tag(e) === 'summary' ? String(e.parentNode.open === true) : a('expanded');
    if (on === 'true') s += ' checked';
    if (on === 'mixed') s += ' mixed';
    if (open) s += open === 'true' ? ' expanded' : ' collapsed';
    ['pressed', 'selected', 'invalid'].forEach(function (n) { if (a(n) === 'true') s += ' ' + n; });
    if (a('current') && a('current') !== 'false') s += ' current';
    if (e.required || a('required') === 'true') s += ' required';
    if (e.readOnly) s += ' readonly';
    if (off(e)) s += ' disabled';
    return focus() === e ? s + ' focused' : s;
  }
  function focus() {
    for (var e = document.activeElement; ;) {
      var n = e && (e.shadowRoot ? e.shadowRoot.activeElement : inner(e) && inner(e).activeElement);
      if (!n) return e;
      e = n;
    }
  }
  function tell(e) { return '[' + ref(e) + '] ' + tag(e) + (name(e) ? ' "' + name(e).slice(0, 60) + '"' : ''); }
  // The page as lines, all of them: what `snapshot` picks from.
  function outline(root) {
    var out = [];
    function line(d, s) { if (s && out.length < 20000) out.push('  '.repeat(Math.min(d, 8)) + s); }
    function words(nodes) { return say(list(nodes).filter(function (c) { return c.nodeType === 3; }).map(function (c) { return c.data; }).join(' '), 300); }
    function flat(e) { var all = e.querySelectorAll('*'); return all.length < 40 && !e.shadowRoot && !e.querySelector(HIT) && list(all).every(function (c) { return INLINE.test(tag(c)) && !c.shadowRoot; }); }
    function walk(e, d, hand) {
      var t = tag(e), st;
      if (out.length >= 20000 || e.getAttribute('aria-hidden') === 'true' || /^(script|style|noscript|svg|template)$/.test(t)) return;
      st = win(e).getComputedStyle(e);
      if (!shown(e, st)) return;
      var point = st.cursor === 'pointer', has = e.querySelector(HIT), slots = t === 'slot' ? e.assignedNodes() : [];
      if (/^i?frame$/.test(t)) {
        var doc = inner(e), from = '';
        try { from = new URL(e.src, location.href).origin; } catch (x) { from = e.src; }
        line(d, '- iframe' + (say(e.title || e.name) ? ' "' + say(e.title || e.name) + '"' : '') + (doc ? '' : ' (' + (from || 'another site') + ': another site, which no tool reads or acts in)'));
        if (doc && doc.body) walk(doc.body, d + 1, false);
        return;
      }
      if (e.matches(HIT) || (point && !hand && !has && t !== 'label' && say(e.innerText))) {
        var r = role(e), n = name(e);
        line(d, '- ' + r + ' [' + ref(e) + ']' + (n ? ' "' + n + '"' : '') + (e.href && e.getAttribute('href') ? ' -> ' + e.getAttribute('href').slice(0, 100) : '') + value(e, r) + states(e));
        if (!has || e.isContentEditable || t === 'select') return;
        d++;
      } else if (/^h[1-6]$/.test(t)) line(d, '# ' + say(e.innerText, 120));
      else if (t === 'img') line(d, say(e.alt) && '- image "' + say(e.alt) + '"');
      else if (t === 'tr' && !has && !e.querySelector('table,img,iframe')) return line(d, '| ' + list(e.cells).map(function (c) { return say(c.innerText, 120); }).join(' | '));
      else if (flat(e)) { if (t !== 'slot' || !slots.length) return line(d, say(e.innerText, 400)); }
      else if (!e.shadowRoot) line(d, words(e.childNodes));
      if (slots.length) line(d, words(slots));
      var kids = slots.length ? slots.filter(function (c) { return c.nodeType === 1; }) : list((e.shadowRoot || e).children);
      for (var i = 0; i < kids.length; i++) walk(kids[i], d + (DEEPER.test(t) ? 1 : 0), point);
    }
    if (root) walk(root, 0, false);
    return out;
  }
  function snapshot(max, o) {
    o = o || {};
    var root = document.body, note = '', modal = list(document.querySelectorAll('dialog:modal')).pop();
    if (o.within) {
      root = refs[o.within] ? get(o.within) : document.querySelector(o.within);
      if (!root) throw new Error('Nothing in the page matches ' + o.within + '.');
    } else if (modal) { root = modal; note = 'Only the open dialog, as the rest can\'t be used: within "body" shows it.\n'; }
    var all = outline(root), key = (o.within || '') + !!o.interactive, was = last;
    if (o.interactive) all = all.filter(function (l) { return /^ *- \w+ \[e\d+\]/.test(l); });
    last = { key: key, lines: all };
    var L = all, from = o.from || 1;
    if (o.diff && was && was.key === key) {
      var count = function (a) { var m = new Map(); a.forEach(function (l) { m.set(l, (m.get(l) || 0) + 1); }); return m; };
      var missing = function (a, b) { var m = count(b); return a.filter(function (l) { var n = m.get(l) || 0; m.set(l, n - 1); return n <= 0; }); };
      L = missing(was.lines, all).map(function (l) { return 'gone: ' + l.trim(); }).concat(missing(all, was.lines).map(function (l) { return 'new: ' + l.trim(); }));
      if (!L.length) note += 'Nothing changed since the last snapshot.';
    } else if (o.diff) note += 'No earlier snapshot of this to compare with, so all of it:\n';
    if (o.find) {
      var re = /^\/(.+)\/([a-z]*)$/.exec(o.find), q = o.find.toLowerCase(), hit = re ? (function (x) { return function (l) { x.lastIndex = 0; return x.test(l); }; })(new RegExp(re[1], re[2])) : function (l) { return l.toLowerCase().indexOf(q) >= 0; };
      var keep = new Set(), found = 0;
      L.forEach(function (l, i) { if (hit(l)) { found++; for (var k = -2; k <= 2; k++) keep.add(i + k); } });
      note += found + ' of ' + L.length + ' lines match ' + o.find + '.\n';
      L = L.filter(function (l, i) { return keep.has(i); });
    }
    var text = '', i = from - 1;
    for (; i < L.length && text.length + L[i].length < max; i++) text += L[i] + '\n';
    return 'Page: ' + document.title + '\nURL: ' + location.href + '\n' + note + text + (i < L.length || from > 1 ? '... lines ' + from + ' to ' + i + ' of ' + L.length + (i < L.length ? ': from ' + (i + 1) + ' goes on, and find or within narrows it down' : '') : '');
  }
  // What shows of an element, in CSS pixels of the page's viewport, also when it is in a frame of the page's own site.
  function rect(e, whole) {
    var first = function (x) { return list(x.getClientRects()).find(function (r) { return r.width > 0 && r.height > 0; }); };
    var b = first(e) || (e.labels && e.labels[0] && first(e.labels[0])) || list(e.querySelectorAll('*')).slice(0, 50).map(first).find(Boolean);
    if (whole && first(e)) b = e.getBoundingClientRect();
    if (!b) return null;
    var p = { l: b.left, t: b.top, r: b.right, b: b.bottom };
    for (var v = win(e); ;) {
      if (!whole) { p.l = Math.max(p.l, 0); p.t = Math.max(p.t, 0); p.r = Math.min(p.r, v.innerWidth); p.b = Math.min(p.b, v.innerHeight); }
      var f = v === window ? null : v.frameElement;
      if (!f) return p;
      var o = corner(f);
      p.l += o.x; p.r += o.x; p.t += o.y; p.b += o.y;
      v = win(f);
    }
  }
  // Where a frame's page begins in the page around it.
  function corner(f) { var b = f.getBoundingClientRect(), c = win(f).getComputedStyle(f); return { x: b.left + f.clientLeft + parseFloat(c.paddingLeft), y: b.top + f.clientTop + parseFloat(c.paddingTop) }; }
  // The innermost element at a point of the page's viewport, through shadow roots and the frames of the page's own site.
  function at(x, y) {
    for (var d = document; ;) {
      var e = d.elementFromPoint(x, y), n;
      while (e && e.shadowRoot && (n = e.shadowRoot.elementFromPoint(x, y)) && n !== e) e = n;
      var doc = e && inner(e);
      if (!doc) return e;
      var o = corner(e);
      x -= o.x; y -= o.y; d = doc;
    }
  }
  function foreign(e) { return !!e && /^(i?frame|embed|object)$/i.test(e.tagName) && !inner(e); }
  function holds(e, n) { for (; n; n = n.parentNode || n.host) if (n === e) return true; return false; }
  function mid(e) { var b = rect(e) || { l: 0, r: 0, t: 0, b: 0 }, o = win(e) === window ? { x: 0, y: 0 } : corner(win(e).frameElement); return { bubbles: true, cancelable: true, view: window, clientX: (b.l + b.r) / 2 - o.x, clientY: (b.t + b.b) / 2 - o.y }; }
  function fire(e, types, o) { types.forEach(function (t) { e.dispatchEvent(new (t.indexOf('pointer') === 0 ? PointerEvent : MouseEvent)(t, o)); }); }
  function input(e, extra) { e.dispatchEvent(new InputEvent('input', Object.assign({ bubbles: true }, extra))); e.dispatchEvent(new Event('change', { bubbles: true })); }
  function into(e) { e.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' }); }
  // A single select left with none chosen goes back to its first option by itself, so one is only ever chosen.
  function choose(e, hits) {
    if (off(e) || hits.some(off)) throw new Error(ref(e) + ' or that option is disabled.');
    if (e.multiple) list(e.options).forEach(function (o) { o.selected = hits.indexOf(o) >= 0; });
    else hits[0].selected = true;
    input(e);
    return 'Selected ' + texts(hits).join(', ') + ' in ' + ref(e);
  }
  function field(id) {
    var e = get(id);
    if (e.isContentEditable || ('value' in e && !/^(checkbox|radio|file|button|submit|reset|image)$/.test(e.type) && tag(e) !== 'button')) return e;
    throw new Error(id + ' is not a text field: use click for checkboxes, radios and buttons, or fill with checked');
  }
  function scroller(e) {
    for (; e && e !== document.body && e !== document.documentElement; e = e.parentElement || (e.getRootNode().host)) {
      var st = win(e).getComputedStyle(e);
      if ((e.scrollHeight > e.clientHeight + 1 && /auto|scroll|overlay/.test(st.overflowY)) || (e.scrollWidth > e.clientWidth + 1 && /auto|scroll|overlay/.test(st.overflowX))) return e;
    }
    return null;
  }
  function words(e) {
    var t = e.innerText || '';
    e.querySelectorAll('*').forEach(function (c) { if (c.shadowRoot) list(c.shadowRoot.children).forEach(function (k) { t += ' ' + words(k); }); var d = inner(c); if (d && d.body) t += ' ' + words(d.body); });
    return t;
  }
  function norm(t) { return t.replace(/\s+/g, ' ').toLowerCase(); }
  return {
    v: V,
    snapshot: snapshot,
    element: get,
    // The ref of the one element a CSS selector matches, for a tool that takes a ref: text and other parts the snapshot gives none.
    refOf: function (selector) {
      var found = document.querySelectorAll(selector);
      if (found.length !== 1) throw new Error(found.length ? found.length + ' elements match ' + selector + ': use one that matches exactly one.' : 'Nothing in the page matches ' + selector + '.');
      return ref(found[0]);
    },
    describe: function (e) { return { role: role(e), name: name(e), secret: secret(e) }; },
    // Whether all that `wait_for` was given holds.
    has: function (q) {
      var all = q.text || q.gone ? norm(words(document.body)) : '', e = q.ref ? (refs[q.ref] && refs[q.ref].deref()) : q.selector ? document.querySelector(q.selector) : null, there = !!e && e.isConnected, seen = there && shown(e, win(e).getComputedStyle(e)) && !!rect(e, true);
      if (q.settle && !moved) { moved = performance.now(); new MutationObserver(function () { moved = performance.now(); }).observe(document, { subtree: true, childList: true, characterData: true, attributes: true }); }
      return (!q.text || all.indexOf(norm(q.text)) >= 0) && (!q.gone || all.indexOf(norm(q.gone)) < 0) && (!(q.ref || q.selector) || { attached: there, visible: seen, hidden: !seen, detached: !there }[q.state || 'attached']) && (!q.settle || (document.readyState === 'complete' && performance.now() - moved > 500));
    },
    click: function (id) {
      var e = get(id);
      if (menu(e)) throw new Error(id + ' is a select, whose menu only the person can use: click one of its options, or choose it with browser__select: ' + options(e));
      if (e.tagName === 'OPTION' && menu(e.closest('select'))) return choose(e.closest('select'), [e]);
      into(e);
      var o = mid(e); fire(e, ['pointerdown', 'mousedown'], o); e.focus && e.focus(); fire(e, ['pointerup', 'mouseup'], o); e.click();
      return 'Clicked ' + id;
    },
    // A right click is the page's own menu only: a real one opens the browser's, over whatever app is in front.
    context: function (id) {
      var e = get(id); into(e);
      var o = Object.assign(mid(e), { button: 2, buttons: 2 }); fire(e, ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'contextmenu'], o);
      return 'Right-clicked ' + id;
    },
    fill: function (id, v) {
      var e = field(id); e.focus();
      if (e.tagName === 'SELECT') return this.select(id, [v]);
      if (e.isContentEditable) e.textContent = v; else e.value = v;
      input(e, { data: v, inputType: 'insertText' });
      return 'Filled ' + id;
    },
    // What a field holds now, for a fill to say when it isn't what was typed; nothing of a secret one.
    now: function (id) { var e = get(id); return secret(e) ? null : e.isContentEditable ? e.innerText : e.value; },
    checked: function (id) { var e = get(id), c = /^(checkbox|radio)$/.test(e.type) ? e.checked : e.getAttribute('aria-checked') === 'true' || e.getAttribute('aria-pressed') === 'true'; if (!/^(checkbox|radio)$/.test(e.type) && !e.hasAttribute('aria-checked') && !e.hasAttribute('aria-pressed')) throw new Error(id + ' is not a checkbox, radio or switch'); return c; },
    type: function (t) {
      var e = focus();
      if (!e || e === document.body) throw new Error('Nothing has focus: click or fill a field first');
      if (e.isContentEditable) document.execCommand('insertText', false, t);
      else {
        var s = e.selectionStart;
        if (s == null) e.value += t; else { e.value = e.value.slice(0, s) + t + e.value.slice(e.selectionEnd); e.setSelectionRange(s + t.length, s + t.length); }
        input(e, { data: t, inputType: 'insertText' });
      }
      return 'Typed ' + t.length + ' characters';
    },
    press: function (combo) {
      var p = combo.split('+'), k = p.pop() || '+', m = p.map(function (x) { return x.toLowerCase(); }), has = function () { return Array.prototype.some.call(arguments, function (x) { return m.indexOf(x) >= 0; }); };
      if (k === 'Space') k = ' ';
      var o = { key: k, code: k.length === 1 ? (/[a-z]/i.test(k) ? 'Key' + k.toUpperCase() : /\d/.test(k) ? 'Digit' + k : k) : k, ctrlKey: has('control', 'ctrl'), shiftKey: has('shift'), altKey: has('alt', 'option'), metaKey: has('meta', 'cmd', 'command'), bubbles: true, cancelable: true };
      var e = focus() || document.body;
      // A synthetic Enter doesn't submit a form by itself, as a real one does.
      if (e.dispatchEvent(new KeyboardEvent('keydown', o)) && k === 'Enter' && e.tagName === 'INPUT' && e.form) e.form.requestSubmit();
      e.dispatchEvent(new KeyboardEvent('keyup', o));
      return 'Pressed ' + combo;
    },
    // Where an element is once it is scrolled to, for real input: the middle of what shows of it. `plain` is false for what a
    // real click would open a native picker on, or has nothing to click; `drag` for what a real drag would start the system's
    // own drag on; `why` says what keeps a click from reaching it, and `frame` that another site's frame lies there.
    locate: function (id) {
      var e = get(id); into(e);
      var p = rect(e), there = !!p && p.r > p.l && p.b > p.t, x = there ? (p.l + p.r) / 2 : 0, y = there ? (p.t + p.b) / 2 : 0;
      var native = menu(e) || e.tagName === 'SELECT' || e.tagName === 'OPTION' && menu(e.closest('select')) || (e.tagName === 'INPUT' && PICKER.test(e.type)), top = there ? at(x, y) : null, l = top && top.closest('label');
      var o = { x: x, y: y, plain: there && !native, drag: !!e.closest('[draggable=true],a[href],img'), frame: foreign(top) };
      if (off(e)) o.why = 'is disabled';
      else if (!p && e.tagName !== 'OPTION') o.why = 'isn\'t shown';
      else if (there && top && !holds(e, top) && !holds(top, e) && !(l && l.control === e)) o.why = 'is covered by ' + tell(top);
      return o;
    },
    // What is at a point of the viewport, for a click there.
    point: function (x, y) {
      var e = at(x, y);
      if (!e) throw new Error('That point is outside the page\'s visible area, ' + innerWidth + 'x' + innerHeight + '.');
      if (foreign(e)) throw new Error('A frame of another site is at that point, which no tool acts in.');
      if (menu(e) || (e.tagName === 'INPUT' && PICKER.test(e.type))) throw new Error(tell(e) + ' is at that point, which opens a system picker: use fill or select with its ref.');
      return tell(e);
    },
    // The element's whole box in the viewport, for a picture of it.
    area: function (id) { var p = rect(get(id), true); if (!p) throw new Error(id + ' isn\'t shown.'); return [p.l, p.t, p.r - p.l, p.b - p.t]; },
    // Focuses a field and selects what it holds, so typed text replaces it. `plain` is false for one real typing can't fill.
    focus_all: function (id) {
      var e = field(id);
      if (off(e) || e.readOnly) throw new Error(id + (e.readOnly ? ' is read-only.' : ' is disabled.'));
      e.scrollIntoView({ block: 'center', behavior: 'instant' }); e.focus();
      if (e.isContentEditable) { var r = e.ownerDocument.createRange(), s = win(e).getSelection(); r.selectNodeContents(e); s.removeAllRanges(); s.addRange(r); return { plain: true }; }
      var plain = e.tagName !== 'SELECT' && !/^(date|datetime-local|month|week|time|color|range)$/.test(e.type);
      if (plain) e.select();
      return { plain: plain };
    },
    // Focuses an element, with the caret at the end of what a field holds.
    focus: function (id) {
      var e = get(id); e.scrollIntoView({ block: 'center', behavior: 'instant' }); e.focus();
      try { if (e.setSelectionRange) e.setSelectionRange(e.value.length, e.value.length); } catch (x) { /* a number or a date has no caret to set */ }
      if (e.isContentEditable) { var s = win(e).getSelection(); s.selectAllChildren(e); s.collapseToEnd(); }
      if (!holds(e, focus())) throw new Error(id + ' can\'t take the focus.');
      return true;
    },
    // Before keys that open a focused select's menu.
    no_menu: function () { var e = focus(); if (menu(e)) throw new Error('The focus is on ' + ref(e) + ', a select, and keys open its menu on the screen: click one of its options, or choose it with browser__select: ' + options(e)); return true; },
    focused: function () { this.no_menu(); var e = focus(); if (!e || e === document.body) throw new Error('Nothing has focus: click or fill a field first'); return true; },
    hover: function (id) { var e = get(id); into(e); fire(e, ['pointerover', 'mouseover', 'pointermove', 'mousemove'], mid(e)); return 'Hovered ' + id; },
    select: function (id, wanted) {
      var e = get(id);
      if (e.tagName !== 'SELECT') throw new Error(id + ' is not a select element: click it, then the option that shows');
      if (wanted.length > 1 && !e.multiple) throw new Error(id + ' takes one option');
      var all = list(e.options), hits = wanted.map(function (v) {
        var o = all.find(function (o) { return o.value === v; }) || all.find(function (o) { return o.text === v.trim(); });
        if (!o) throw new Error('No option of ' + id + ' has the value or label "' + v + '". It has ' + options(e));
        return o;
      });
      return choose(e, hits);
    },
    scroll: function (a) {
      var e = a.ref ? get(a.ref) : null, page = document.scrollingElement || document.documentElement;
      if (e && !a.to && !a.x && !a.y) { into(e); return 'Scrolled ' + a.ref + ' into view'; }
      var box = (e && scroller(e)) || (!e && page.scrollHeight <= page.clientHeight + 1 && page.scrollWidth <= page.clientWidth + 1 && scroller(at(innerWidth / 2, innerHeight / 2))) || page;
      if (a.to === 'top') box.scrollTop = 0;
      else if (a.to === 'bottom') box.scrollTop = box.scrollHeight;
      else if (a.to === 'left') box.scrollLeft = 0;
      else if (a.to === 'right') box.scrollLeft = box.scrollWidth;
      else box.scrollBy({ left: a.x || 0, top: a.y || 0, behavior: 'instant' });
      var most = box.scrollHeight - box.clientHeight;
      return 'Scrolled ' + (box === page ? 'the page' : tell(box)) + ' to ' + Math.round(box.scrollTop) + ' of ' + most + ' px' + (box.scrollTop >= most - 1 ? ', its end' : '');
    },
    drag: function (from, to) {
      var a = get(from), b = get(to), dt = new DataTransfer(), o = mid(a);
      into(a);
      fire(a, ['pointerdown', 'mousedown'], o);
      var d = function (e, t) { e.dispatchEvent(new DragEvent(t, Object.assign(mid(e), { dataTransfer: dt }))); };
      d(a, 'dragstart'); d(b, 'dragenter'); d(b, 'dragover'); d(b, 'drop'); d(a, 'dragend');
      fire(b, ['pointerup', 'mouseup'], mid(b));
      return 'Dragged ' + from + ' to ' + to;
    },
    // How the page loaded and runs, from the browser's own measurements.
    vitals: function () {
      var got = {}, kinds = ['paint', 'largest-contentful-paint', 'layout-shift', 'longtask', 'event'], all = kinds.map(function (k) {
        try { var o = new PerformanceObserver(function (l) { got[k] = (got[k] || []).concat(l.getEntries()); }); o.observe({ type: k, buffered: true, durationThreshold: 16 }); return o; } catch (x) { return null; }
      });
      return new Promise(function (done) { setTimeout(done, 300); }).then(function () {
        all.forEach(function (o) { if (o) o.disconnect(); });
        var ms = function (n) { return n == null ? null : Math.round(n); }, nav = performance.getEntriesByType('navigation')[0] || {}, res = performance.getEntriesByType('resource'), g = function (k) { return got[k] || []; };
        var lcp = g('largest-contentful-paint').pop(), fcp = g('paint').find(function (p) { return p.name === 'first-contentful-paint'; }), shifts = g('layout-shift').filter(function (s) { return !s.hadRecentInput; }), slow = g('event').filter(function (e) { return e.interactionId; }).sort(function (a, b) { return b.duration - a.duration; })[0], long = g('longtask'), kind = {};
        // What a request is, by what came back rather than what asked for it: a stylesheet was once counted as "other".
        var type = function (r) { var t = r.contentType || ''; return /^(fetch|xmlhttprequest|beacon)$/.test(r.initiatorType) ? 'fetch' : /css/.test(t) ? 'css' : /javascript|ecmascript/.test(t) ? 'script' : /^image\//.test(t) ? 'image' : /^font\/|woff|opentype|truetype/.test(t) ? 'font' : /html/.test(t) ? 'document' : r.initiatorType || 'other'; };
        res.forEach(function (r) { var k = kind[type(r)] = kind[type(r)] || { count: 0, bytes: 0 }; k.count++; k.bytes += r.transferSize || 0; });
        var row = function (r) { return { url: r.name.slice(0, 200), ms: ms(r.duration), bytes: r.transferSize, startedAt: ms(r.startTime) }; };
        return {
          url: location.href, ttfbMs: ms(nav.responseStart), domContentLoadedMs: ms(nav.domContentLoadedEventEnd), loadMs: ms(nav.loadEventEnd), fcpMs: fcp ? ms(fcp.startTime) : null,
          lcp: lcp ? { ms: ms(lcp.startTime), element: lcp.element ? tell(lcp.element) : null, url: (lcp.url || '').slice(0, 200) } : null,
          cls: Math.round(shifts.reduce(function (s, e) { return s + e.value; }, 0) * 1000) / 1000, shifted: shifts.sort(function (a, b) { return b.value - a.value; }).slice(0, 3).map(function (s) { return { score: Math.round(s.value * 1000) / 1000, atMs: ms(s.startTime), elements: list(s.sources || []).map(function (x) { return x.node && x.node.nodeType === 1 && x.node.isConnected ? tell(x.node) : null; }).filter(Boolean).slice(0, 3) }; }),
          slowestInteraction: slow ? { ms: ms(slow.duration), type: slow.name, target: slow.target && slow.target.nodeType === 1 ? tell(slow.target) : null } : null,
          longTasks: { count: long.length, totalMs: ms(long.reduce(function (s, t) { return s + t.duration; }, 0)), blockingMs: ms(long.reduce(function (s, t) { return s + Math.max(0, t.duration - 50); }, 0)) },
          requests: { count: res.length, bytes: res.reduce(function (s, r) { return s + (r.transferSize || 0); }, 0), byType: kind, slowest: res.slice().sort(function (a, b) { return b.duration - a.duration; }).slice(0, 8).map(row), largest: res.slice().sort(function (a, b) { return (b.transferSize || 0) - (a.transferSize || 0); }).slice(0, 8).map(row) },
          domNodes: document.getElementsByTagName('*').length
        };
      });
    }
  };
})());
"#;

/// Tells one version of the helper from the next: a page keeps what it was sent until it loads again, so after a plugin
/// update an open page had the old one, without the functions the tools call.
const STAMP: u32 = {
    let (bytes, mut hash, mut i) = (HELPER.as_bytes(), 0x811c_9dc5_u32, 0);
    while i < bytes.len() {
        hash = (hash ^ bytes[i] as u32).wrapping_mul(0x0100_0193);
        i += 1;
    }
    hash
};

/// The body of an async function for `eval` that runs `code` with the helper in `w`.
pub fn script(code: &str) -> String {
    script_after(code, 0)
}

/// `script`, whose helper, when the page has none yet, numbers its refs after `known`: a page that came after another in its
/// tab gives none of the refs that one gave.
fn script_after(code: &str, known: u64) -> String {
    format!("var V = {STAMP}, N = {known};{HELPER}{code}")
}

/// The numbers of the refs (`[e12]`) in what the helper said, which holds the page's own words too: one no page's refs get to
/// is none, as counting on from a huge one would give every element the same.
pub fn refs_in(words: &str) -> impl Iterator<Item = u64> {
    words.split("[e").skip(1).filter_map(|rest| rest.split_once(']')?.0.parse().ok().filter(|number| *number < 1_000_000_000))
}

/// An agent's script as the body of a function: one expression is returned, as `document.title` in a console gives its value,
/// where it gave nothing.
pub fn returning(script: &str) -> String {
    const STATEMENTS: [&str; 15] = ["const", "let", "var", "if", "for", "while", "do", "switch", "try", "throw", "return", "function", "class", "async", "//"];
    let one = script.trim().trim_end_matches(';').trim_end();
    let first = one.split(|c: char| !c.is_alphanumeric() && c != '/').next().unwrap_or_default();
    if one.is_empty() || one.contains([';', '\n']) || one.starts_with('{') || STATEMENTS.contains(&first) {
        return script.to_owned();
    }
    format!("return ({one});")
}

/// The body of an async function for `eval` that calls `w.<func>(<args>)` and returns what it gives. The arguments are
/// JSON, which is valid JavaScript, so nothing the agent sent can end the call early.
pub fn body(func: &str, args: &[Value], known: u64) -> String {
    let args: Vec<String> = args.iter().map(Value::to_string).collect();
    script_after(&format!("return w.{func}({});", args.join(", ")), known)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_helper_is_balanced_and_has_every_function_the_tools_call() {
        assert!(HELPER.len() < 32_000, "{} bytes", HELPER.len());
        for (open, close) in [('(', ')'), ('{', '}'), ('[', ']')] {
            // Brackets in the regexes and strings are few and paired, so the counts match.
            assert_eq!(HELPER.matches(open).count(), HELPER.matches(close).count(), "{open}{close}");
        }
        for func in ["snapshot:", "element:", "describe:", "has:", "click:", "context:", "fill:", "now:", "checked:", "type:", "press:", "hover:", "select:", "scroll:", "drag:", "locate:", "point:", "area:", "focus_all:", "focus:", "focused:", "no_menu:", "vitals:", "refOf:"] {
            assert!(HELPER.contains(&format!("\n    {func}")), "{func}");
        }
        // It runs in an isolated world and leaves one global, and nothing in it loads or sends anything.
        assert_eq!(HELPER.matches("window.__wingsAgent").count(), 4);
        assert!(!HELPER.contains("fetch(") && !HELPER.contains("XMLHttpRequest") && !HELPER.contains("eval("));
    }

    /// A page open during a plugin update kept the helper it had, without the functions the new tools call.
    #[test]
    fn a_page_with_another_versions_helper_builds_this_one() {
        assert!(HELPER.starts_with("var w = window.__wingsAgent && window.__wingsAgent.v === V ? window.__wingsAgent : ") && HELPER.contains("\n    v: V,"));
        assert!(script("x").starts_with(&format!("var V = {STAMP}, N = 0;var w = ")));
    }

    #[test]
    fn the_outline_never_prints_a_password_a_card_or_a_one_time_code() {
        // What the outline prints of a field's value goes through `secret` first, and so does what a fill reads back.
        assert!(HELPER.contains("return secret(e) ? ' value=(hidden)' : ' value=\"' + String(e.value)"));
        assert!(function("now: function", "checked: function").contains("return secret(e) ? null"));
        let secret = function("function secret", "function off");
        for kind in ["'password'", "passwords.has(e)", "passw|", "cc-", "one-time-code", "current-password", "new-password"] {
            assert!(secret.contains(kind), "{kind} is hidden");
        }
        assert_eq!(HELPER.matches("String(e.value)").count(), 1, "no other place prints a field's value");
    }

    /// The body of one of the helper's functions, to the next one.
    fn function(name: &str, next: &str) -> &'static str {
        let from = &HELPER[HELPER.find(name).unwrap()..];
        &from[..from.find(next).unwrap()]
    }

    #[test]
    fn a_select_is_changed_only_once_every_wanted_option_is_found() {
        // One with a wrong option went back to its first one, said "Selected 1 option(s)", and told the page it had changed.
        let select = function("select: function", "scroll: function");
        assert!(select.find("No option of").unwrap() < select.find("return choose(e, hits)").unwrap() && !select.contains(".selected ="), "{select}");
        let choose = function("function choose", "function field");
        assert!(choose.find(".selected = ").unwrap() < choose.find("input(e)").unwrap());
        assert!(choose.contains("'Selected ' + texts(hits)"), "it names what it chose");
        assert!(function("fill: function", "now: function").contains("return this.select(id, [v])"), "a select is filled by the same rules");
    }

    #[test]
    fn nothing_opens_a_selects_menu_on_the_persons_screen() {
        let click = function("click: function", "context: function");
        assert!(click.find("menu(e)").unwrap() < click.find("pointerdown").unwrap(), "a select is refused before it is pressed");
        assert!(function("no_menu: function", "focused: function").contains("if (menu(e)) throw"));
        assert!(function("point: function", "area: function").contains("if (menu(e) ||"), "nor by a click at its place");
    }

    /// Another site's frame, which may be signed in, is neither read nor clicked: a click at a point there, or on what it lies
    /// over, is refused.
    #[test]
    fn a_frame_of_another_site_is_named_and_never_acted_in() {
        assert!(function("function inner", "function secret").contains("f.contentDocument"));
        assert!(function("point: function", "area: function").contains("if (foreign(e)) throw"));
        assert!(function("locate: function", "point: function").contains("frame: foreign(top)"));
    }

    #[test]
    fn element_gives_the_node_of_a_ref_and_fails_as_get_does_for_a_stale_one() {
        // The app resolves an upload's ref with `window.__wingsAgent.element(ref)`: it is the same lookup the other tools use.
        assert!(HELPER.contains("element: get,"));
        let get = &HELPER[HELPER.find("function get(id)").unwrap()..];
        assert!(get[..get.find("return e;").unwrap()].contains("is stale or unknown"));
        assert!(body("element", &[json!("e12")], 0).ends_with(r#"return w.element("e12");"#) && script("x").ends_with('x'));
    }

    #[test]
    fn a_call_is_the_helper_then_a_return_with_the_arguments_as_json() {
        let script = body("fill", &[json!("e3"), json!("a\"); alert(1); (\"")], 41);
        assert!(script.contains(", N = 41;"));
        assert_eq!(refs_in("- a [e3] \"x [e\" [e12], [ex] [e9007199254740993] [e7").collect::<Vec<_>>(), [3, 12]);
        assert!(script.ends_with(r#"return w.fill("e3", "a\"); alert(1); (\"");"#));
        assert!(body("snapshot", &[json!(SNAPSHOT_MAX), json!({})], 0).ends_with("return w.snapshot(12000, {});"));
    }

    #[test]
    fn one_expression_is_returned_and_anything_else_runs_as_it_is() {
        assert_eq!(returning("document.title"), "return (document.title);");
        assert_eq!(returning(" await fetch('/x').then(r => r.status); "), "return (await fetch('/x').then(r => r.status));");
        for whole in ["return 1", "const a = 1; return a", "if (x) return 2", "let a = 3\nreturn a", "{ return 1 }", "", "throw new Error('x')"] {
            assert_eq!(returning(whole), whole);
        }
    }

    /// The helper on a real page (`tests/helper.html`) in Google Chrome, headless: what it reads and refuses. Ignored, as it
    /// needs Chrome: `cargo test -p browser --all-features -- --ignored the_helper_in_chrome`, with `CHROME` naming another.
    #[test]
    #[ignore]
    fn the_helper_in_chrome() {
        let steps = r#"
            var out = {}, ref = function (name) { return (w.snapshot(1e6, {}).match(new RegExp('\\[(e\\d+)\\] "' + name)) || [])[1]; };
            function step(name, f) { try { out[name] = f(); } catch (x) { out[name] = 'ERR ' + x.message; } }
            step('all', function () { return w.snapshot(1e6, {}); });
            step('cut', function () { return w.snapshot(300, {}); });
            step('rest', function () { return w.snapshot(1e6, { from: 60 }); });
            step('find', function () { return w.snapshot(1e6, { find: 'row 15' }); });
            step('within', function () { return w.snapshot(1e6, { within: '#card' }); });
            step('controls', function () { return w.snapshot(1e6, { interactive: true }); });
            step('same', function () { w.snapshot(1e6, { within: '#card' }); return w.snapshot(1e6, { within: '#card', diff: true }); });
            step('diff', function () { document.querySelector('#card h3').textContent = 'Changed'; return w.snapshot(1e6, { within: '#card', diff: true }); });
            step('covered', function () { return w.locate(ref('Covered')).why; });
            step('disabled', function () { return w.locate(ref('Off')).why; });
            step('frame button', function () { return w.locate(ref('Frame button')).why || 'free'; });
            step('slotted', function () { return w.locate(ref('Slotted button')).why || 'free'; });
            step('foreign', function () { var f = document.getElementById('other'); f.scrollIntoView({ block: 'center' }); var b = f.getBoundingClientRect(); return w.point(b.x + 20, b.y + 20); });
            step('frame fill', function () { w.fill(ref('Frame field'), 'hi'); return w.now(ref('Frame field')); });
            step('now secret', function () { return [w.now(ref('Pass')), w.now(ref('Code'))]; });
            step('shown password', function () { document.getElementById('pass').type = 'text'; return w.snapshot(1e6, { find: 'Pass' }) + w.snapshot(1e6, { find: 'Secret word' }); });
            step('checked', function () { return w.checked(ref('Agree')); });
            step('not a checkbox', function () { return w.checked(ref('Editor')); });
            step('wrong option', function () { return w.select(ref('Kind'), ['Nope']); });
            step('disabled option', function () { return w.select(ref('Kind'), ['Never']); });
            step('option click', function () { return w.click(ref('Questions')) + ' ' + document.getElementById('kind').value; });
            step('select click', function () { return w.click(ref('Kind')); });
            step('box', function () { return w.scroll({ ref: ref('Deep'), to: 'bottom' }); });
            step('has', function () { return [w.has({ text: 'frame  BUTTON' }), w.has({ gone: 'Orders' }), w.has({ selector: '#nope', state: 'hidden' }), w.has({ selector: '#off', state: 'visible' }), w.has({ text: 'Shadow button' })]; });
            step('ref of', function () { return w.element(w.refOf('#card h3')).tagName; });
            step('ref of many', function () { return w.refOf('#card h3, #card button'); });
            step('ref of none', function () { return w.refOf('#nope'); });
            // Requests by what they are, whatever asked for them: Wings' Chromium once said "other" for a linked stylesheet.
            var real = performance.getEntriesByType.bind(performance), sent = function (by, type) { return { name: 'x', initiatorType: by, contentType: type, transferSize: 1, duration: 1, startTime: 1 }; };
            performance.getEntriesByType = function (t) { return t === 'resource' ? [sent('other', 'text/css'), sent('link', 'text/css'), sent('css', 'font/woff2'), sent('fetch', 'application/json'), sent('script', 'text/javascript'), sent('img', '')] : real(t); };
            w.vitals().then(function (v) { out.kinds = v.requests.byType; }, function (x) { out.kinds = 'ERR ' + x.message; }).then(function () {
                var p = document.createElement('pre'); p.id = 'out'; p.textContent = JSON.stringify(out); document.body.appendChild(p);
            });"#;
        let dir = std::env::temp_dir().join(format!("wings-helper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let page = dir.join("page.html");
        std::fs::write(&page, format!("{}<script>addEventListener('load', function () {{ {} }});</script>", include_str!("../tests/helper.html"), script(steps).replace("</script", "<\\/script"))).unwrap();
        let chrome = std::env::var("CHROME").unwrap_or_else(|_| "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into());
        let dom = std::process::Command::new(chrome)
            .args(["--headless=new", "--disable-gpu", "--window-size=1000,800", "--virtual-time-budget=4000", "--dump-dom"])
            .arg(format!("--user-data-dir={}", dir.join("profile").display()))
            .arg(format!("file://{}", page.display()))
            .output()
            .unwrap();
        std::fs::remove_dir_all(&dir).ok();
        let dom = String::from_utf8_lossy(&dom.stdout).into_owned();
        let out = dom.split_once("<pre id=\"out\">").expect("the page ran").1.split_once("</pre>").unwrap().0.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
        let out: Value = serde_json::from_str(&out).unwrap();
        let text = |key: &str| out[key].as_str().unwrap_or_default().to_owned();
        let all = text("all");
        for line in [
            "textbox [e1] \"Full name\" required", "checkbox [e2] \"Agree\"", "button [e5] \"Trash\"", "\"Off\" disabled", "\"Editor\" value=\"edit me\"", "\"Pass\" value=(hidden)", "\"Code\" value=(hidden)",
            "\"Kind\" value=\"Pick one\" options:", "\"Tags\" value=none options:", "\"More\" collapsed", "  - button [", "\"Card button\"", "\"Pointer row\"", "\nPlain bold tail\n", "| Ana | 31", "\"Shadow button\"",
            "Slotted words", "\"Slotted button\"", "- iframe \"Own\"\n  - button", "\"Frame field\"", "another site, which no tool reads or acts in",
        ] {
            assert!(all.contains(line), "{line:?} in\n{all}");
        }
        for hidden in ["hunter2", "424242", "Folded away", "Other button"] {
            assert!(!all.contains(hidden), "{hidden}");
        }
        assert!(text("cut").contains("goes on, and find or within narrows it down"), "{}", text("cut"));
        assert!(text("rest").contains("Row 199") && !text("rest").contains("# Orders"));
        assert!(text("find").contains("lines match row 15") && text("find").contains("Row 150") && !text("find").contains("Row 100"));
        assert!(text("within").contains("Card title") && !text("within").contains("Orders"));
        assert!(text("controls").contains("Card button") && !text("controls").contains("# Card title"));
        assert!(text("same").contains("Nothing changed"));
        assert!(text("diff").contains("gone: # Card title") && text("diff").contains("new: # Changed"), "{}", text("diff"));
        assert!(text("covered").starts_with("is covered by [") && text("covered").contains("Veil"), "{}", text("covered"));
        assert_eq!((text("disabled"), text("frame button"), text("slotted")), ("is disabled".into(), "free".into(), "free".into()));
        assert!(text("foreign").starts_with("ERR A frame of another site"));
        assert_eq!((out["frame fill"].clone(), out["now secret"].clone(), out["checked"].clone()), (json!("hi"), json!([null, null]), json!(false)));
        assert!(text("shown password").matches("value=(hidden)").count() >= 2, "{}", text("shown password"));
        assert!(text("not a checkbox").contains("is not a checkbox"));
        assert!(text("wrong option").contains("No option of") && text("disabled option").contains("is disabled"));
        assert!(text("option click").starts_with("Selected \"Questions\"") && text("option click").ends_with(" q"));
        assert!(text("select click").contains("is a select, whose menu only the person can use"));
        assert!(text("box").ends_with("its end"), "{}", text("box"));
        assert_eq!(out["has"], json!([true, false, true, true, true]));
        assert_eq!(text("ref of"), "H3");
        assert!(text("ref of many").starts_with("ERR 2 elements match") && text("ref of none").starts_with("ERR Nothing in the page matches #nope"), "{} {}", text("ref of many"), text("ref of none"));
        let kinds: Vec<(String, u64)> = out["kinds"].as_object().unwrap().iter().map(|(kind, k)| (kind.clone(), k["count"].as_u64().unwrap())).collect();
        assert_eq!(kinds, [("css".into(), 2), ("fetch".into(), 1), ("font".into(), 1), ("img".into(), 1), ("script".into(), 1)], "{}", out["kinds"]);
    }
}
