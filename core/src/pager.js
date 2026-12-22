(() => {
  const M = document.querySelector("main.jw-page[data-pages]");
  if (!M) return;
  const c = JSON.parse(M.dataset.pages), X = 96 / 25.4, G = 24, H = c.h * X, T = c.m[0] * X, B = c.m[2] * X, S = H + G, R = H - T - B;
  document.body.classList.add("jw-paged");
  const bk = document.createElement("div"), sh = document.createElement("div");
  bk.className = "jw-book";
  bk.style.width = c.w + "mm";
  sh.className = "jw-pg-sheets";
  sh.setAttribute("aria-hidden", "true");
  M.before(bk);
  bk.append(sh, M);
  const BLK = ":scope>:is(p,ul,ol,div,blockquote,pre,table,figure,dl,h1,h2,h3,h4,h5,h6,section,nav,hr)";
  // a list breaks between its items (and inside an item between its blocks)
  const open = (e) =>
    /^(UL|OL|DL)$/.test(e.tagName) ||
    (/^(LI|BLOCKQUOTE|DD)$/.test(e.tagName) || e.matches("div:not(.jw-chart,.jw-anchor,.page-break),section.footnotes")) && !!e.querySelector(BLK);
  // a long table breaks between body rows: never before the first one or across a rowspan; the header rows repeat
  const live = (s) => s ? [...s.rows].filter((r) => !r.matches(".jw-pg,.jw-pg-head")) : [];
  const rows = (t, o) => {
    const tu = o[o.length - 1],
      hd = live(t.tHead),
      bd = live(t.tBodies[0]),
      n = Math.max(1, ...[...hd, ...bd].map((r) => [...r.cells].reduce((s, c) => s + c.colSpan, 0)));
    let cv = 0;
    bd.forEach((e, i) => {
      if (i > 0 && i > cv) o.push({ e, f: false, r: { n, hd } });
      for (const c of e.cells) cv = Math.max(cv, i + c.rowSpan - 1);
    });
    tu.ld = bd[0] || hd[hd.length - 1];
  };
  const units = () => {
    const o = [];
    let f = false;
    const w = (p) => {
      for (const e of p.children) {
        if (e.matches("script,style,.jw-shape")) continue;
        if (open(e)) {
          w(e);
          continue;
        }
        o.push({ e, f });
        f = e.matches(".page-break,.jw-slide");
        if (e.tagName == "TABLE") rows(e, o);
      }
    };
    w(M);
    return o;
  };
  const place = (y, h, f) => {
    const k = Math.max(0, Math.floor(y / S)), i = y - k * S, hd = k * S + T, nx = (k + 1) * S + T;
    if (i < T - .5) return hd;
    const at = i <= T + 1;
    if (f) return at ? y : nx;
    return at || i + h <= H - B + .5 || h > R ? y : nx;
  };
  // a text goes on on the next sheet between its lines (2 stay together, as in print) — the same rules as the editor's paginate.ts
  const lines = (e, z) => {
    const y0 = e.getBoundingClientRect().top, o = [], out = [], r = document.createRange();
    const w = document.createTreeWalker(
      e,
      5,
      (n) => n.nodeType == 1 && getComputedStyle(n).float != "none" ? 2 : n.nodeType == 3 || n.matches("img,video,math") ? 1 : 3,
    );
    for (let n = w.nextNode(); n; n = w.nextNode()) {
      const t = n;
      if (t.nodeType == 1) {
        const b = t.getBoundingClientRect();
        if (b.height) o.push({ a: b.top, b: b.bottom, at: (g) => t.before(g) });
        continue;
      }
      r.selectNodeContents(t);
      for (const b of r.getClientRects()) {
        if (!b.width && !b.height) continue;
        const m = (b.top + b.bottom) / 2;
        const find = () => {
          let lo = 0, hi = t.length - 1;
          while (lo < hi) {
            const k = (lo + hi) >> 1;
            r.setStart(t, k);
            r.setEnd(t, k + 1);
            const c = r.getClientRects(), l = c[c.length - 1];
            if (l && l.bottom > m) hi = k;
            else lo = k + 1;
          }
          return lo;
        };
        o.push({ a: b.top, b: b.bottom, find, at: (g, k) => t.splitText(k).before(g) });
      }
    }
    let bt = -Infinity;
    for (const b of o) {
      if (b.a + (b.b - b.a) * .4 >= bt) {
        out.push({ y: out.length ? ((b.a + bt) / 2 - y0) / z : 0, b });
        bt = b.b;
      } else bt = Math.max(bt, b.b);
    }
    return out;
  };
  const flow = (y, h, L, wh, f) => {
    if (L.length < 4 || (wh && h <= R)) return { y: place(y, h, f), c: [] };
    const a = place(y, L[2], f), c = [];
    let top = a, from = 0;
    for (;;) {
      const s = Math.floor((top + L[from]) / S + 1e-6), end = s * S + H - B + .5;
      if (top + h <= end) return { y: a, c };
      let i = from + 1;
      while (i < L.length && top + (L[i + 1] ?? h) <= end) i++;
      i = Math.min(i, L.length - 2);
      if (i < from + 2) {
        const nx = place(y, R, f);
        return !from && nx > a + .5 ? { y: nx, c: flow(nx, h, L, wh).c } : { y: a, c };
      }
      const g = (s + 1) * S + T - top - L[i];
      c.push({ i, g });
      top += g;
      from = i;
    }
  };
  const opens = (e) => {
    if (e.tagName != "P") return Infinity;
    const c = getComputedStyle(e);
    return (parseFloat(c.lineHeight) || parseFloat(c.fontSize) * 1.5) * 2;
  };
  const gap = (e) => {
    const p = e.previousElementSibling;
    return p ? parseFloat(getComputedStyle(p).marginBottom) || 0 : 0;
  };
  const hf = (t, n, N) => {
    if (!t || !t.trim()) return null;
    const p = t.split("|").map((s) => s.trim().replace(/\{(title|pages|page)\}/g, (_, k) => ({ title: c.title, pages: N, page: n })[k]));
    return p.length == 1 ? ["", p[0], ""] : p.length == 2 ? [p[0], "", p[1]] : p.slice(0, 3);
  };
  const spec = new Map();
  const lay = () => {
    let end = 0, cuts = [];
    for (const g of M.querySelectorAll(".jw-pg-l")) {
      const p = g.parentNode;
      g.remove();
      p.normalize();
    }
    for (let pass = 0; pass < 4; pass++) {
      const r0 = M.getBoundingClientRect(), z = r0.height / (M.offsetHeight || 1) || 1;
      const L = units(), rs = L.map((u) => u.e.getBoundingClientRect()), tp = rs.map((r) => (r.top - r0.top) / z), hs = rs.map((r) => r.height / z);
      // what must fit: a table taller than a sheet only its start; a moved row brings copies of the header rows
      const ft = hs.map((h, i) => L[i].ld && h > R ? (L[i].ld.getBoundingClientRect().bottom - rs[i].top) / z : h);
      const hh = L.map((u) => u.r ? u.r.hd.reduce((s, r) => s + r.getBoundingClientRect().height / z, 0) : 0);
      let mv = 0, sf = 0, ch = false;
      const pu = [];
      end = 0;
      cuts = [];
      L.forEach((u, i) => {
        const was = spec.get(u.e), nat = tp[i] - mv - (was ? was.d : 0);
        mv += was ? was.d : 0;
        const y = nat + sf;
        const keep = /^H[1-6]$/.test(u.e.tagName) && i + 1 < L.length ? Math.min(ft[i + 1], opens(L[i + 1].e)) + 12 : 0;
        let t = place(y, ft[i] + keep <= R ? ft[i] + keep : ft[i], u.f), inn = 0;
        if (/^(P|PRE)$/.test(u.e.tagName) && (t != y || hs[i] > R)) {
          const ln = lines(u.e, z), f = flow(y, hs[i], ln.map((l) => l.y), u.e.tagName == "PRE", u.f);
          t = f.y;
          for (const c of f.c) {
            cuts.push({ b: ln[c.i].b, g: c.g });
            inn += c.g;
          }
        }
        const D = t > y + .5 ? t - y + hh[i] : 0;
        sf += D + inn;
        end = Math.max(end, y + D + inn + hs[i]);
        if (D <= .5) {
          if (was) {
            spec.delete(u.e);
            u.e.style.removeProperty("--jw-mt");
            was.g && was.g.forEach((x) => x.remove());
            ch = true;
          }
          return;
        }
        const cm = was ? was.m - was.d : u.r ? 0 : Math.max(parseFloat(getComputedStyle(u.e).marginTop) || 0, gap(u.e)),
          s = { m: Math.round((cm + D) * 10) / 10, d: was ? was.d : D, g: was && was.g };
        if (!was || Math.abs(s.m - was.m) > .5) ch = true;
        spec.set(u.e, s);
        if (u.r) {
          // a row takes no margin: a gap row, then the header copies, before it
          if (!s.g) {
            const tr = document.createElement("tr"), td = document.createElement("td");
            tr.className = "jw-pg";
            td.colSpan = u.r.n;
            tr.append(td);
            s.g = [tr, ...u.r.hd.map((r) => Object.assign(r.cloneNode(true), { className: "jw-pg-head" }))];
            u.e.before(...s.g);
          }
          s.g[0].firstChild.style.height = Math.max(0, s.m - hh[i]) + "px";
        } else u.e.style.setProperty("--jw-mt", s.m + "px");
        pu.push({ e: u.e, nat, s });
      });
      if (!ch) break;
      const r1 = M.getBoundingClientRect().top;
      let sum = 0;
      for (const p of pu) {
        p.s.d = Math.max(0, (p.e.getBoundingClientRect().top - r1) / z - p.nat - sum);
        sum += p.s.d;
      }
    }
    // last first: a cut splits the text it is in, and all places are looked up before
    for (const c of cuts) c.k = c.b.find && c.b.find();
    for (const c of cuts.reverse()) {
      const g = document.createElement("span");
      g.className = "jw-pg-l";
      g.style.height = c.g + "px";
      c.b.at(g, c.k);
    }
    const N = Math.max(1, Math.floor(Math.max(0, end + B - .5) / S) + 1);
    M.style.setProperty("--jw-book-h", N * S - G + "px");
    const line = (cls, p, mm) => {
      if (!p) return "";
      const d = document.createElement("div");
      d.className = "jw-pg-hf " + cls;
      d.style[cls == "head" ? "top" : "bottom"] = mm + "mm";
      d.style.padding = "0 " + c.m[1] + "mm 0 " + c.m[3] + "mm";
      for (const x of p) {
        const s = document.createElement("span");
        s.textContent = x;
        d.append(s);
      }
      return d;
    };
    sh.replaceChildren(...Array.from({ length: N }, (_, i) => {
      const d = document.createElement("div");
      d.className = "jw-pg-sheet";
      d.style.top = i * S + "px";
      d.style.height = H + "px";
      d.append(line("head", hf(c.head, i + 1, N), c.m[0] / 2) || "", line("foot", hf(c.foot, i + 1, N), c.m[2] / 2) || "");
      return d;
    }));
  };
  const fit = () => {
    bk.style.zoom = "";
    const w = bk.offsetWidth, a = document.documentElement.clientWidth - 16;
    bk.style.zoom = w > a ? String(a / w) : "";
  };
  lay();
  fit();
  addEventListener("load", lay);
  document.fonts && document.fonts.ready.then(lay);
  addEventListener("resize", fit);
})();
