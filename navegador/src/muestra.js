// Un trozo de lo que dice la página, para saber en qué idioma está.
(() => {
  if (!document.body) return ""; const w = document.createTreeWalker(document.body, 5, { acceptNode: x => x.nodeType === 1 ? (/^(SCRIPT|STYLE|NOSCRIPT|TEXTAREA|PRE|CODE|SVG|TEMPLATE)$/i.test(x.tagName) ? 2 : 3) : 1 });
  let t = "", x, n = 0; while (t.length < 6000 && n++ < 8000 && (x = w.nextNode())) { const s = x.data.trim(); if (s.length > 2) t += s + (s.length > 60 ? ". " : " "); }
  return JSON.stringify([document.documentElement.lang || "", t]);
})()
