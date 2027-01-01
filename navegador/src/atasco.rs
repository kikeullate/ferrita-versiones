//! Páginas que se quedan pensando. Si una lleva un rato sin que llegue nada, se apunta cómo está todo el motor, para saber
//! después qué pasó sin que nadie tenga que teclear nada. No se guardan direcciones ni nombres de servidores: el apunte va en los informes.
use std::{collections::{BTreeMap, VecDeque}, fmt::Write, fs, path::{Path, PathBuf}, sync::{atomic::{AtomicU64, Ordering::Relaxed}, Arc, Mutex}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

const PACIENCIA: Duration = Duration::from_secs(20);
/// Con el hilo principal parado tanto tiempo no responde ninguna pestaña: se cierra, y la ventana lo arranca otra vez con las mismas páginas.
const COLGADO: u64 = 60_000;
/// `cabeza`: lo que tardó en llegar el principio de la página.
struct Pagina { sitio: String, desde: Instant, cabeza: Option<Duration>, dicho: bool }
/// Lo que se cuenta aunque no se atasque nada: con qué se dibuja y lo que han tardado las últimas páginas.
#[derive(Default)] struct Marcha { notas: BTreeMap<&'static str, String>, cargas: VecDeque<String>, nuevo: bool }
pub struct Atasco { m: Mutex<Marcha>, p: Mutex<BTreeMap<u64, Pagina>>, /** Cuándo dio la última vuelta el hilo principal, en milisegundos. */ vuelta: AtomicU64, inicio: Instant, ocupado: AtomicU64 }
impl Atasco {
    pub fn vigilar(ruta: PathBuf) -> Arc<Self> {
        let a = Arc::new(Self { m: Default::default(), p: Default::default(), vuelta: AtomicU64::new(0), inicio: Instant::now(), ocupado: AtomicU64::new(0) }); let x = Arc::downgrade(&a);
        let _ = std::thread::Builder::new().name("atasco".into()).spawn(move || { let mut fijo = false; loop {
            std::thread::sleep(Duration::from_secs(4)); let Some(a) = x.upgrade() else { return }; a.contar(&ruta.with_file_name("web-marcha.txt"));
            // Mientras trabaja en una vuelta; si solo espera a que haya algo que hacer, no está parado.
            let parado = a.inicio.elapsed().as_millis() as u64 - a.vuelta.load(Relaxed); let quieto = a.ocupado.load(Relaxed) == 1 && parado > 8000; if quieto && parado > COLGADO { eprintln!("motor-web: colgado desde hace {parado} ms, me cierro"); unsafe { libc::_exit(71) } }
            let v: Vec<(String, Duration, bool)> = a.p.lock().unwrap().values_mut().filter(|p| !p.dicho && p.desde.elapsed() > PACIENCIA).map(|p| { p.dicho = true; (p.sitio.clone(), p.desde.elapsed(), p.cabeza.is_some()) }).collect();
            if v.is_empty() && (!quieto || fijo) { fijo = quieto; continue } fijo = quieto;
            let mut t = String::new(); let _ = writeln!(t, "hora: {}", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()));
            let mut ya = vec![]; for (s, d, c) in &v { let _ = writeln!(t, "{}: {}, {} s", if *c { "página a medias" } else { "página sin respuesta" }, apodo(&mut ya, s), d.as_secs()); } red(&mut t); let _ = writeln!(t, "hilo principal: {} desde hace {parado} ms", if a.ocupado.load(Relaxed) == 1 { "trabajando" } else { "esperando" });
            for (h, e, d) in servo::waiting_requests(Duration::from_secs(5)).into_iter().take(60) { let h = apodo(&mut ya, &h.to_string()); let _ = writeln!(t, "petición: {h}, espera a: {e}, {} s", d.as_secs()); }
            estado(&mut t); eprintln!("motor-web: hay algo atascado; lo apunto en {}", ruta.display()); for l in t.lines().take_while(|l| !l.starts_with("hilo ")) { eprintln!("motor-web: {l}") } if let Some(d) = ruta.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(&ruta, t);
        } }); a
    }
    pub fn empieza(&self, id: u64, u: &url::Url) { if matches!(u.scheme(), "http" | "https") { self.p.lock().unwrap().insert(id, Pagina { sitio: u.host_str().unwrap_or("").into(), desde: Instant::now(), cabeza: None, dicho: false }); } }
    /// Ya ha llegado el principio de la página.
    pub fn llega(&self, id: u64) { if let Some(p) = self.p.lock().unwrap().get_mut(&id) { p.cabeza.get_or_insert(p.desde.elapsed()); } }
    pub fn acaba(&self, id: u64, entera: bool) {
        let Some(p) = self.p.lock().unwrap().remove(&id) else { return }; let s = |d: Duration| format!("{:.1} s", d.as_secs_f32()); let mut m = self.m.lock().unwrap();
        if m.cargas.len() >= 30 { m.cargas.pop_front(); } // Sin decir qué web es: este apunte se guarda aunque todo vaya bien.
        m.cargas.push_back(format!("{}: empieza {}, {} {}", if p.sitio.ends_with("youtube.com") { "YouTube" } else { "otra" }, p.cabeza.map_or("nunca".into(), s), if entera { "entera" } else { "la dejan" }, s(p.desde.elapsed()))); m.nuevo = true
    }
    pub fn nota(&self, que: &'static str, v: String) { eprintln!("motor-web: {que}: {v}"); let mut m = self.m.lock().unwrap(); m.notas.insert(que, v); m.nuevo = true }
    fn contar(&self, f: &Path) {
        let mut m = self.m.lock().unwrap(); if !std::mem::take(&mut m.nuevo) { return } let mut t = String::new();
        for (k, v) in &m.notas { let _ = writeln!(t, "{k}: {v}"); } red(&mut t); for c in &m.cargas { let _ = writeln!(t, "página: {c}"); }
        drop(m); if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(f, t);
    }
    pub fn vuelta(&self, trabaja: bool) { self.vuelta.store(self.inicio.elapsed().as_millis() as u64, Relaxed); self.ocupado.store(trabaja as u64, Relaxed) }
}
/// Cómo se ha portado la red desde que se abrió el navegador.
fn red(t: &mut String) {
    let r = servo::network_summary(); for (n, [v, l, m, p]) in [("nombres", r.lookups), ("conexiones", r.connections)] { let _ = writeln!(t, "red, {n}: {v}, de más de un segundo {l}, fallidas {m}, la peor {p} ms"); }
    let _ = writeln!(t, "red, preguntas repetidas por no tener respuesta: {}; respuestas cortadas que se han seguido: {}", r.repeated, r.resumed);
}
/// En vez del nombre de un servidor, un número que es el mismo en todo el apunte: basta para saber si es siempre el mismo. YouTube se dice, porque va por su camino.
fn apodo(ya: &mut Vec<String>, h: &str) -> String {
    if ["youtube.com", "googlevideo.com", "ytimg.com"].iter().any(|y| h == *y || h.ends_with(&format!(".{y}"))) { return "YouTube".into() }
    let k = ya.iter().position(|x| x == h).unwrap_or_else(|| { ya.push(h.into()); ya.len() - 1 }); format!("servidor {}", k + 1)
}
#[test] fn apodos() { let mut v = vec![]; assert_eq!(["a.es", "b.es", "a.es", "r1.googlevideo.com", "miyoutube.com"].map(|h| apodo(&mut v, h)), ["servidor 1", "servidor 2", "servidor 1", "YouTube", "servidor 3"]) }
fn lee(r: impl AsRef<Path>) -> String { fs::read_to_string(r).unwrap_or_default().trim().to_string() }
/// Los hilos, con lo que esperan, y las conexiones, por puerto y estado.
fn estado(t: &mut String) {
    if let Ok(d) = fs::read_dir("/proc/self/task") { for h in d.flatten() { let p = h.path(); let s = lee(p.join("stat")); let c: Vec<&str> = s.rsplit(')').next().unwrap_or("").split_whitespace().collect(); let _ = writeln!(t, "hilo {}: {} {} cpu {}", lee(p.join("comm")), c.first().unwrap_or(&"?"), lee(p.join("wchan")), c.get(11).and_then(|a| a.parse::<u64>().ok()).unwrap_or(0) + c.get(12).and_then(|a| a.parse::<u64>().ok()).unwrap_or(0)); } }
    let mios: std::collections::BTreeSet<String> = fs::read_dir("/proc/self/fd").into_iter().flatten().flatten().filter_map(|f| fs::read_link(f.path()).ok()?.to_str()?.strip_prefix("socket:[")?.strip_suffix(']').map(String::from)).collect();
    for f in ["tcp", "tcp6", "udp", "udp6"] { let mut n: BTreeMap<String, u32> = BTreeMap::new(); for l in lee(format!("/proc/self/net/{f}")).lines().skip(1) { let c: Vec<&str> = l.split_whitespace().collect(); if c.len() < 10 || !mios.contains(c[9]) { continue } *n.entry(format!("puerto {} estado {} colas {} reloj {}", c[2].rsplit(':').next().and_then(|p| u32::from_str_radix(p, 16).ok()).unwrap_or(0), c[3], c[4], c[5].split(':').next().unwrap_or(""))).or_default() += 1; } for (k, n) in n { let _ = writeln!(t, "conexión {f}: {n} × {k}"); } }
}
