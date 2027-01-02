#!/usr/bin/env python3
"""Las listas de anuncios y rastreadores que vienen con Ferrita: filtros.py DESTINO
Salen de sitios públicos en GitHub, en el momento de construir; la ventana las pone al día después.
EasyList y EasyPrivacy: GPL 3 o CC BY-SA 3.0. uBlock Origin y sus recursos: GPL 3."""
import base64, json, os, re, sys, urllib.request, concurrent.futures as cf
R = 'https://raw.githubusercontent.com/'
U = R + 'uBlockOrigin/uAssets/gh-pages/'
# Los mismos nombres y direcciones que `sistema/navegador/src/anuncios.rs`.
LISTAS = {'1-easylist.txt': [U + 'thirdparties/easylist.txt'], '2-easyprivacy.txt': [U + 'thirdparties/easyprivacy.txt'], '3-ublock.txt': [U + 'filters/filters.min.txt'], '4-privacidad.txt': [U + 'filters/privacy.min.txt'], '5-arreglos.txt': [U + 'filters/unbreak.min.txt'], '6-rapidos.txt': [U + 'filters/quick-fixes.min.txt'],
          '7-espanol.txt': [R + f'easylist/easylistspanish/master/easylistspanish/easylistspanish_{x}.txt' for x in ('adservers', 'thirdparty', 'specific_block', 'specific_hide', 'allowlist')]}
B = R + 'gorhill/uBlock/master/src/'
TIPOS = {'js': 'application/javascript', 'gif': 'image/gif', 'png': 'image/png', 'html': 'text/html', 'css': 'text/css', 'json': 'application/json', 'txt': 'text/plain', 'mp3': 'audio/mp3', 'mp4': 'video/mp4', 'xml': 'text/xml'}
def trae(u):
    with urllib.request.urlopen(urllib.request.Request(u, headers={'User-Agent': 'traer'}), timeout=60) as r: return r.read()
def main(d):
    os.makedirs(d, exist_ok=True); js = trae(B + 'js/redirect-resources.js').decode(); rec = []
    for n, c in re.findall(r"\[ '([^']+)', \{(.*?)\n    \} \]", js, re.S):
        t = TIPOS.get(n.rsplit('.', 1)[-1]) if '.' in n else 'text/plain'
        if not t or 'params:' in c or 'requiresTrust' in c: continue
        a = re.search(r'alias:\s*(\[.*?\]|\'[^\']*\')', c, re.S); rec.append((n, re.findall(r"'([^']+)'", a[1]) if a else [], t))
    with cf.ThreadPoolExecutor(8) as p:
        x = list(p.map(lambda r: dict(name=r[0], aliases=r[1], kind=dict(mime=r[2]), content=base64.b64encode(trae(B + 'web_accessible_resources/' + r[0])).decode()), rec))
        l = {n: p.submit(lambda us: b'\n'.join(map(trae, us)), us) for n, us in LISTAS.items()}
        for n, f in l.items():
            b = f.result(); assert b.count(b'\n') > 300, f'{n}: lista demasiado corta'; open(os.path.join(d, n), 'wb').write(b)
    assert len(x) > 30; json.dump(x, open(os.path.join(d, 'recursos.json'), 'w')); print(len(x), 'recursos;', ', '.join(f'{n} {os.path.getsize(os.path.join(d, n)) // 1024} KB' for n in l))
main(sys.argv[1])
