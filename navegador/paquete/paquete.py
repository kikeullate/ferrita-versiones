#!/usr/bin/env python3
"""Reúne el motor web y todo lo que necesita para funcionar en Ferrita, que no trae la biblioteca de C.
Uso: paquete.py TALLER MOTOR ARCH   deja TALLER/web/raiz (irá en /usr/lib/ferrita/web) y TALLER/web/licencias

Los programas ajenos salen de los paquetes de Arch de un día fijo, comprobando su suma. De cada uno solo se
coge lo que hace falta: se parte del motor y de los complementos de la lista y se siguen sus dependencias."""
import sys, os, re, glob, shutil, subprocess, hashlib, tarfile, concurrent.futures as cf
T, MOTOR, ARCH = sys.argv[1:4]
AQUI = os.path.dirname(os.path.abspath(__file__)); DL = f"{T}/dl"; W = f"{T}/web"; R = f"{W}/raiz"; X = f"{W}/abiertos"
REPOS = ["core", "extra"]

GST = {
    "gstreamer": "coreelements",
    "gst-plugins-base": "alsa ogg opus vorbis",
    "gst-plugins-base-libs": "app audioconvert audiomixer audiorate audioresample audiotestsrc gio opengl overlaycomposition pbtypes playback rawparse subparse typefindfunctions videoconvertscale videorate videotestsrc volume",
    "gst-plugins-good": "alaw audiofx audioparsers autodetect deinterlace flac flv icydemux id3demux interleave isomp4 jpeg matroska mpg123 mulaw pulseaudio rtp rtpmanager video4linux2 videocrop videofilter vpx wavparse",
    "gst-plugins-bad": "opusparse",
    "gst-plugins-bad-libs": "audiobuffersplit codecalpha ivfparse mpegtsdemux videoparsersbad",
    "gst-plugin-dav1d": "dav1d",
    "gst-plugin-va": "va",
    "gst-libav": "libav",
    "libnice": "nice",
}
# Controladores de Mesa para PC. En /usr/lib/dri son enlaces a uno solo.
DRI = "crocus i915 iris kms_swrast nouveau r300 r600 radeonsi swrast virtio_gpu vmwgfx zink".split()
VIDEO = ["mesa:nouveau", "mesa:r600", "mesa:radeonsi", "mesa:virtio_gpu", "intel-media-driver:iHD"]
LETRAS = {"ttf-liberation": "*.ttf", "ttf-dejavu": "DejaVuSans*.ttf DejaVuSerif*.ttf", "noto-fonts-emoji": "NotoColorEmoji.ttf", "wqy-microhei": "*.ttc"}
# Se abren con dlopen: no salen en la lista de dependencias.
SUELTAS = ["libEGL_mesa.so.0", "libGLX_mesa.so.0", "libGLESv2.so.2", "libGL.so.1", "libEGL.so.1", "libgcc_s.so.1", "libnss_dns.so.2", "libnss_files.so.2", "libresolv.so.2", "libpthread.so.0", "libdl.so.2", "librt.so.1", "libwayland-egl.so.1"]

def baja(url, a):
    if not os.path.exists(a):
        subprocess.run(["curl", "-sSfL", "--retry", "3", url, "-o", a + ".parte"], check=True); os.replace(a + ".parte", a)
def huella(a):
    with open(a, "rb") as f: return hashlib.file_digest(f, "sha256").hexdigest()
def campo(d, k):
    m = re.search(rf"^%{k}%\n(.*?)(?:\n\n|\Z)", d, re.S | re.M); return m[1].split("\n") if m else []

fichas, quien = {}, {}   # paquete -> (repositorio, archivo, suma, versión, licencia); archivo de /usr/lib -> paquete
def indices():
    os.makedirs(DL, exist_ok=True)
    for r in REPOS:
        baja(f"{ARCH}/{r}/os/x86_64/{r}.files", f"{DL}/{r}.files")
        n = None; fic = {}
        with tarfile.open(f"{DL}/{r}.files") as z:
            for m in z:
                if not m.isfile(): continue
                d, q = m.name.split("/"); fic.setdefault(d, {})[q] = z.extractfile(m).read().decode()
        for f in fic.values():
            d = f["desc"]; n = campo(d, "NAME")[0]
            if n in fichas: continue
            fichas[n] = (r, campo(d, "FILENAME")[0], campo(d, "SHA256SUM")[0], campo(d, "VERSION")[0], ", ".join(campo(d, "LICENSE")))
            for l in f.get("files", "").split("\n"):
                if re.fullmatch(r"usr/lib/[^/]+\.so[.\d]*", l): quien.setdefault(l[8:], []).append(n)

usados = set()
def abre(n):
    d = f"{X}/{n}"
    if n in usados: return d
    r, a, s, *_ = fichas[n]; baja(f"{ARCH}/{r}/os/x86_64/{a}", f"{DL}/{a}")
    if huella(f"{DL}/{a}") != s: sys.exit(f"{a}: la suma no coincide")
    shutil.rmtree(d, ignore_errors=True); os.makedirs(d); subprocess.run(["tar", "-C", d, "-xf", f"{DL}/{a}"], check=True, stderr=subprocess.DEVNULL); usados.add(n); return d

def necesita(a):
    s = subprocess.run(["readelf", "-dW", a], capture_output=True, text=True, check=True).stdout
    return re.findall(r"\(NEEDED\).*\[(.+?)\]", s)
def busca(so):
    """De dónde sale una biblioteca: primero lo que compilamos nosotros; si no, su paquete."""
    p = f"{W}/ffmpeg/lib/{so}"
    if os.path.exists(p): return p
    c = quien.get(so)
    if not c:   # alguna va en una carpeta propia, como la de PulseAudio
        for n in usados:
            for x in glob.glob(f"{X}/{n}/usr/lib/*/{so}"): return x
        return None
    # Si la tienen varios, el que se llame como ella o ya se use.
    n = min(c, key=lambda n: (n not in usados, n.startswith("lib32") or "-git" in n or n.endswith(("-debug", "-full")), len(n)))
    if len(c) > 1: print(f"  {so}: {', '.join(c)} -> {n}")
    return f"{abre(n)}/usr/lib/{so}"
def pon(a, b, modo=0o644):
    os.makedirs(os.path.dirname(b), exist_ok=True); shutil.copyfile(a, b); os.chmod(b, modo)

indices(); shutil.rmtree(R, ignore_errors=True); shutil.rmtree(f"{W}/licencias", ignore_errors=True); os.makedirs(X, exist_ok=True)
todos = [*GST, *LETRAS, "mesa", "intel-media-driver", "glibc", "alsa-lib", "alsa-topology-conf", "alsa-ucm-conf", "libglvnd", "llvm-libs"]
with cf.ThreadPoolExecutor(6) as e: list(e.map(lambda n: baja(f"{ARCH}/{fichas[n][0]}/os/x86_64/{fichas[n][1]}", f"{DL}/{fichas[n][1]}"), [n for n in todos if n in fichas]))

pon(MOTOR, f"{R}/motor-web", 0o755); cola = [f"{R}/motor-web"]
for n, l in GST.items():
    for x in l.split(): d = f"{R}/gst/libgst{x}.so"; pon(f"{abre(n)}/usr/lib/gstreamer-1.0/libgst{x}.so", d, 0o755); cola.append(d)
m = abre("mesa"); os.makedirs(f"{R}/lib/dri")
hechos = {}
for x in [f"mesa:{x}_dri.so" for x in DRI] + [f"{x}_drv_video.so" for x in VIDEO]:
    n, f = x.split(":"); o = os.path.realpath(f"{abre(n)}/usr/lib/dri/{f}"); d = f"{R}/lib/dri/{f}"
    if o.startswith("/usr/lib"): o = f"{X}/{n}{o}"
    if o in hechos: os.symlink(hechos[o], d)
    elif os.path.dirname(o).endswith("/usr/lib"): cola.append(o); os.symlink(f"../{os.path.basename(o)}", d); SUELTAS.append(os.path.basename(o))
    else: pon(o, d, 0o755); hechos[o] = f; cola.append(d)
pon(f"{m}/usr/lib/gbm/dri_gbm.so", f"{R}/lib/gbm/dri_gbm.so", 0o755); cola.append(f"{R}/lib/gbm/dri_gbm.so")
pon(f"{m}/usr/share/glvnd/egl_vendor.d/50_mesa.json", f"{R}/egl/50_mesa.json")
puestas, faltan = set(), {}
def sigue(so, de):
    if so in puestas: return
    puestas.add(so); o = busca(so)
    if not o or not os.path.exists(o): faltan[so] = de; return
    pon(os.path.realpath(o), f"{R}/lib/{so}", 0o755); cola.append(f"{R}/lib/{so}")
for so in ["ld-linux-x86-64.so.2", *SUELTAS]: sigue(so, "lista")
while cola:
    a = cola.pop()
    for so in necesita(a): sigue(so, os.path.basename(a))
if faltan: sys.exit("faltan bibliotecas: " + ", ".join(f"{a} (la pide {b})" for a, b in faltan.items()))

# LLVM pide libxml2 y esta los datos de ICU, 33 MB de tablas de idiomas que aquí no usa nadie: se dejan vacíos.
for a in glob.glob(f"{R}/lib/libicudata.so.*"):
    v = a.rsplit(".", 1)[1]
    subprocess.run(["cc", "-shared", "-nostdlib", "-x", "c", "-", "-o", a, f"-Wl,-soname,{os.path.basename(a)}"], input=f"__attribute__((aligned(16))) const char icudt{v}_dat[64] = {{0}};".encode(), check=True)

a = abre("alsa-lib"); shutil.copytree(f"{a}/usr/share/alsa", f"{R}/alsa", dirs_exist_ok=True)
for n, g in LETRAS.items():
    d = abre(n)
    for g in g.split():
        for x in glob.glob(f"{d}/usr/share/fonts/**/{g}", recursive=True): pon(x, f"{R}/letras/{os.path.basename(x)}")
pon(f"{AQUI}/fuentes.conf", f"{R}/fuentes.conf")

subprocess.run([sys.executable, "-I", f"{AQUI}/filtros.py", f"{R}/filtros"], check=True)

L = f"{W}/licencias"; os.makedirs(L)
with open(f"{L}/LISTAS-DE-ANUNCIOS.txt", "w") as o:
    o.write("EasyList, EasyPrivacy y EasyList Spanish: The EasyList authors, https://easylist.to, GPL 3 o CC BY-SA 3.0 o posterior.\n"
            "Listas de uBlock Origin y sus recursos (recursos.json): Raymond Hill y otros, https://github.com/uBlockOrigin/uAssets y https://github.com/gorhill/uBlock, GPL 3.\n")
with open(f"{L}/COMPONENTES.txt", "w") as o:
    o.write("Programas ajenos que acompañan al motor web, sacados de los paquetes de Arch Linux.\nSu código está en https://gitlab.archlinux.org/archlinux/packaging/packages/NOMBRE\n\n")
    for n in sorted(usados): r, f, s, v, l = fichas[n]; o.write(f"{n} {v} | {l}\n")
for n in sorted(usados):
    for d in glob.glob(f"{X}/{n}/usr/share/licenses/*"): shutil.copytree(d, f"{L}/{os.path.basename(d)}", dirs_exist_ok=True)
for x in glob.glob(f"{W}/ffmpeg/licencia/*"): pon(x, f"{L}/ffmpeg/{os.path.basename(x)}")
t = sum(os.lstat(os.path.join(d, f)).st_size for d, _, fs in os.walk(R) for f in fs)
print(f"{len(usados)} paquetes, {len(puestas)} bibliotecas, {t / 1e6:.0f} MB")
for s, a in sorted(((os.lstat(p).st_size, p) for d, _, fs in os.walk(R) for f in fs for p in [os.path.join(d, f)]), reverse=True)[:25]: print(f"{s / 1e6:7.1f} {a[len(R) + 1:]}")
