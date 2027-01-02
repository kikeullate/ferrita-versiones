// Lo que recoge el texto de una página para traducirlo y lo pone en su sitio. Va dentro de la propia página; no sale nada del equipo.
(() => {
  const K = "__NOMBRE__"; if (window[K]) return;
  const FUERA = new Set("SCRIPT STYLE NOSCRIPT TEXTAREA PRE CODE KBD SAMP TT VAR SVG MATH CANVAS IFRAME OBJECT VIDEO AUDIO HEAD TEMPLATE".split(" "));
  const LINEA = new Set("A SPAN B I EM STRONG SMALL BIG MARK ABBR CITE Q SUB SUP U S TIME LABEL FONT BDI BDO INS DEL DFN WBR CODE KBD SAMP VAR TT IMG SVG".split(" "));
  const letras = /\p{L}{2}/u, suelto = /^\s*(https?:\/\/|www\.)?[^\s@]*[@/][^\s]*\s*$/;
  let hechas = new WeakMap(), pend = new Map(), cola = [], dadas = new Map(), n = 0, deshacer = [], titulo = null, vivo = true;
  const nom = e => (e.tagName || "").toUpperCase();
  const fuera = e => FUERA.has(nom(e)) || e.translate === false || e.classList?.contains("notranslate") || e.isContentEditable;
  // Una palabra de programa en medio de una frase se queda como está, pero la frase la necesita.
  const fija = e => ["CODE", "KBD", "SAMP", "VAR", "TT"].includes(nom(e)) || e.translate === false || e.classList?.contains("notranslate");
  const enLinea = x => x.nodeType === 3 || x.nodeType === 8 || x.nodeType === 1 && LINEA.has(nom(x)) && !x.shadowRoot && [...x.children].every(enLinea) && /^(inline|contents)/.test(getComputedStyle(x).display) && !/absolute|fixed/.test(getComputedStyle(x).position);
  const textos = (x, v, f = false) => { if (x.nodeType === 3) v.push([x, f]); else if (x.nodeType === 1 && !["SVG", "IMG"].includes(nom(x))) { f ||= fija(x); for (const h of x.childNodes) textos(h, v, f); } return v; };
  const quiere = t => letras.test(t) && !suelto.test(t);
  const pon = (x, u) => { let d = hechas.get(x); if (d && d === (u.t ?? 0)) return; pend.set(x, u); };
  const grupo = g => {
    while (g.length && g[0].nodeType !== 1 && !g[0].data.trim()) g.shift(); while (g.length && g.at(-1).nodeType !== 1 && !g.at(-1).data.trim()) g.pop(); if (!g.length) return;
    const directo = g.some(x => x.nodeType === 3 && letras.test(x.data)), palabras = g.length > 1 ? g.map(x => x.textContent).join("").split(/\s+/).length : 0, suma = /^(P|H[1-6]|FIGCAPTION|BLOCKQUOTE)$/.test(nom(g[0].parentNode)) && palabras > 5;
    // Varios enlaces seguidos, sin texto entre ellos, son cosas distintas: cada uno por su cuenta.
    if (!directo && !suma || g.length === 1 && g[0].nodeType === 1) { for (const x of g) if (x.nodeType === 1 && !fuera(x)) recoge(x); return; }
    const h = []; g.forEach((x, i) => { for (const [t, f] of textos(x, [])) if (t.data) h.push({ x: t, i, e: x.nodeType === 1, f }); });
    if (!h.some(t => !t.f && quiere(t.x.data)) || h.every(t => hechas.get(t.x) === t.x.data)) return;
    if (h.length > 60) { for (const t of h) if (!t.f && quiere(t.x.data)) pend.set(t.x, { h: [{ ...t, i: 0, e: false }], g: [t.x] }); return; }
    pend.set(h[0].x, { h, g });
  };
  const recoge = e => {
    if (e.nodeType === 3) e = e.parentNode; if (!e || fuera(e)) return;
    if (e.shadowRoot) { mira.observe(e.shadowRoot, QUE); hijos(e.shadowRoot); }
    const p = e.placeholder; if (p && /^(INPUT|TEXTAREA)$/.test(nom(e)) && quiere(p)) pend.set(e, { a: "placeholder", e });
    if (nom(e) === "INPUT" && /^(button|submit|reset)$/.test(e.type) && quiere(e.value)) pend.set(e, { a: "value", e });
    hijos(e);
  };
  const hijos = e => { let g = []; for (const x of [...e.childNodes]) { if (enLinea(x)) { if (x.nodeType !== 8) g.push(x); continue; } if (g.length) grupo(g); g = []; if (x.nodeType === 1) recoge(x); } if (g.length) grupo(g); };
  // Lo que la página cambia después también se traduce. De lo nuestro no se entera: se vacía cada vez que se escribe.
  const QUE = { childList: true, subtree: true, characterData: true }; const nuevos = new Set();
  const mira = new MutationObserver(l => { for (const m of l) { if (m.type === "characterData") { if (hechas.get(m.target) !== m.target.data) nuevos.add(m.target); } else for (const x of m.addedNodes) nuevos.add(x); } });
  const repasa = () => {
    if (!nuevos.size) return; const v = [...nuevos]; nuevos.clear(); const ya = new Set();
    for (let x of v) { if (!x.isConnected) continue; if (x.nodeType !== 1 || enLinea(x)) { while (x.parentNode?.nodeType === 1 && enLinea(x)) x = x.parentNode; } if (x.nodeType === 11) { hijos(x); continue; } let p = x, d = false; while (p) { if (ya.has(p)) { d = true; break; } p = p.parentNode; } if (d) continue; ya.add(x); if (x.closest?.("script,style,pre,textarea,[translate=no],.notranslate")) continue; recoge(x); }
  };
  const arriba = u => { const e = u.e || u.h[0].x.parentElement; if (!e?.isConnected) return Infinity; const r = e.getBoundingClientRect(); if (!r.width && !r.height) return 1e9; return r.bottom < 0 ? 5e5 - r.bottom : r.top > innerHeight ? 1000 + r.top : r.top; };
  const lote = () => {
    if (!vivo) return ""; for (const [x] of pend) if (!x.isConnected) pend.delete(x);
    const r = []; if (titulo === null && quiere(document.title)) { titulo = document.title; dadas.set(++n, { t: titulo }); r.push([n, [[titulo, 0, 0, 0]]]); }
    if (pend.size) { const o = [...pend].map(([x, u]) => [arriba(u), x, u]).sort((a, b) => a[0] - b[0]); let c = 0;
      for (const [, x, u] of o) { const v = u.a ? [[u.e[u.a], 0, 0, 0]] : u.h.map(h => [h.x.data, h.i, +h.e, +h.f]); const l = v.reduce((s, t) => s + t[0].length, 0); if (c && c + l > 900) break; c += l; pend.delete(x); if (u.h) u.antes = u.h.map(h => h.x.data); dadas.set(++n, u); r.push([n, v]); } }
    return r.length ? JSON.stringify(r) : "";
  };
  const aplica = (u, v) => {
    if (u.t !== undefined) { if (document.title === u.t) { const o = u.t; document.title = v.map(x => x[1]).join(""); const t = document.title; deshacer.push(() => { if (document.title === t) document.title = o; }); } return; }
    if (u.a) { const o = u.e[u.a], t = v.map(x => x[1]).join("").trim(); u.e[u.a] = t; deshacer.push(() => { if (u.e[u.a] === t) u.e[u.a] = o; }); return; }
    // Si la página lo ha cambiado mientras tanto, lo volverá a pedir.
    if (u.h.some((h, i) => !h.x.isConnected || h.x.data !== u.antes[i])) { for (const h of u.h) if (h.x.isConnected) nuevos.add(h.x); return; }
    const padre = u.g[0].parentNode; if (!padre || u.g.some(x => x.parentNode !== padre)) return; const orden = [], puestas = new Set(), sobra = [], escrito = [];
    const di = (x, t) => { hechas.set(x, t); if (x.data !== t) x.data = t; escrito.push([x, t]); };
    for (const [i, t] of v) { const h = u.h[i]; if (puestas.has(i) && !h.e) { const x = document.createTextNode(t); hechas.set(x, t); sobra.push(x); orden.push([h.i, x]); continue; } puestas.add(i); di(h.x, h.f ? u.antes[i] : t); if (!orden.some(o => o[1] === u.g[h.i])) orden.push([h.i, u.g[h.i]]); }
    u.h.forEach((h, i) => { if (!puestas.has(i) && !h.f) di(h.x, ""); });
    const antes = [...u.g]; let cambia = sobra.length > 0; for (let i = 1; i < orden.length; i++) if (orden[i][0] < orden[i - 1][0]) cambia = true;
    if (cambia) {
      // Lo que no tiene texto (una imagen) sigue detrás de lo que tenía delante.
      const con = new Set(orden.map(o => o[1])), lista = []; let k = 0; while (k < antes.length && !con.has(antes[k])) lista.push(antes[k++]);
      for (const [i, x] of orden) { lista.push(x); if (x === antes[i]) for (let j = i + 1; j < antes.length && !con.has(antes[j]); j++) lista.push(antes[j]); }
      const fin = antes.at(-1).nextSibling; for (const x of lista) padre.insertBefore(x, fin);
    }
    deshacer.push(() => { for (const x of sobra) x.remove(); u.h.forEach((h, i) => { const e = escrito.find(e => e[0] === h.x); if (e && h.x.data === e[1]) h.x.data = u.antes[i]; hechas.delete(h.x); }); if (cambia && antes.every(x => x.parentNode === padre)) { const f = document.createComment(""); padre.insertBefore(f, antes[0]); for (const x of antes) padre.insertBefore(x, f); f.remove(); } });
  };
  const api = {
    pide() { mirar(mira.takeRecords()); repasa(); return lote(); },
    pon(r) { mirar(mira.takeRecords()); for (const [i, v] of r) { const u = dadas.get(i); dadas.delete(i); if (u && v) try { aplica(u, v); } catch { } } mira.takeRecords(); return api.pide(); },
    quita() { vivo = false; mira.disconnect(); for (const f of deshacer.reverse()) try { f(); } catch { } delete window[K]; return ""; },
  };
  const mirar = l => { for (const m of l) { if (m.type === "characterData") { if (hechas.get(m.target) !== m.target.data) nuevos.add(m.target); } else for (const x of m.addedNodes) nuevos.add(x); } };
  Object.defineProperty(window, K, { value: api, configurable: true, enumerable: false });
  mira.observe(document.documentElement, QUE); if (document.body) recoge(document.body);
})()
