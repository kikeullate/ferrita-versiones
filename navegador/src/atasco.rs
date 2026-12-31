//! Páginas que se quedan pensando. Si una lleva un rato sin que llegue nada, se apunta cómo está todo el motor, para saber
//! después qué pasó sin que nadie tenga que teclear nada. No se guardan direcciones: solo el nombre del servidor.
use std::{collections::BTreeMap, fmt::Write, fs, path::{Path, PathBuf}, sync::{atomic::{AtomicU64, Ordering::Relaxed}, Arc, Mutex}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

const PACIENCIA: Duration = Duration::from_secs(20);
struct Pagina { sitio: String, desde: Instant, dicho: bool }
pub struct Atasco { p: Mutex<BTreeMap<u64, Pagina>>, /** Cuándo dio la última vuelta el hilo principal, en milisegundos. */ vuelta: AtomicU64, inicio: Instant, ocupado: AtomicU64 }
impl Atasco {
    pub fn vigilar(ruta: PathBuf) -> Arc<Self> {
        let a = Arc::new(Self { p: Default::default(), vuelta: AtomicU64::new(0), inicio: Instant::now(), ocupado: AtomicU64::new(0) }); let x = Arc::downgrade(&a);
        let _ = std::thread::Builder::new().name("atasco".into()).spawn(move || { let mut fijo = false; loop {
            std::thread::sleep(Duration::from_secs(4)); let Some(a) = x.upgrade() else { return };
            // Mientras trabaja en una vuelta; si solo espera a que haya algo que hacer, no está parado.
            let parado = a.inicio.elapsed().as_millis() as u64 - a.vuelta.load(Relaxed); let quieto = a.ocupado.load(Relaxed) == 1 && parado > 8000;
            let v: Vec<(String, Duration)> = a.p.lock().unwrap().values_mut().filter(|p| !p.dicho && p.desde.elapsed() > PACIENCIA).map(|p| { p.dicho = true; (p.sitio.clone(), p.desde.elapsed()) }).collect();
            if v.is_empty() && (!quieto || fijo) { fijo = quieto; continue } fijo = quieto;
            let mut t = String::new(); let _ = writeln!(t, "hora: {}", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()));
            for (s, d) in &v { let _ = writeln!(t, "página sin respuesta: {s}, {} s", d.as_secs()); } let _ = writeln!(t, "hilo principal: {} desde hace {parado} ms", if a.ocupado.load(Relaxed) == 1 { "trabajando" } else { "esperando" });
            for (h, e, d) in servo::waiting_requests(Duration::from_secs(5)).into_iter().take(60) { let _ = writeln!(t, "petición: {h}, espera a: {e}, {} s", d.as_secs()); }
            estado(&mut t); eprintln!("motor-web: hay algo atascado; lo apunto en {}", ruta.display()); for l in t.lines().take_while(|l| !l.starts_with("hilo ")) { eprintln!("motor-web: {l}") } if let Some(d) = ruta.parent() { let _ = fs::create_dir_all(d); } let _ = fs::write(&ruta, t);
        } }); a
    }
    pub fn empieza(&self, id: u64, u: &url::Url) { if matches!(u.scheme(), "http" | "https") { self.p.lock().unwrap().insert(id, Pagina { sitio: u.host_str().unwrap_or("").into(), desde: Instant::now(), dicho: false }); } }
    pub fn acaba(&self, id: u64) { self.p.lock().unwrap().remove(&id); }
    pub fn vuelta(&self, trabaja: bool) { self.vuelta.store(self.inicio.elapsed().as_millis() as u64, Relaxed); self.ocupado.store(trabaja as u64, Relaxed) }
}
fn lee(r: impl AsRef<Path>) -> String { fs::read_to_string(r).unwrap_or_default().trim().to_string() }
/// Los hilos, con lo que esperan, y las conexiones, por puerto y estado.
fn estado(t: &mut String) {
    if let Ok(d) = fs::read_dir("/proc/self/task") { for h in d.flatten() { let p = h.path(); let s = lee(p.join("stat")); let c: Vec<&str> = s.rsplit(')').next().unwrap_or("").split_whitespace().collect(); let _ = writeln!(t, "hilo {}: {} {} cpu {}", lee(p.join("comm")), c.first().unwrap_or(&"?"), lee(p.join("wchan")), c.get(11).and_then(|a| a.parse::<u64>().ok()).unwrap_or(0) + c.get(12).and_then(|a| a.parse::<u64>().ok()).unwrap_or(0)); } }
    let mios: std::collections::BTreeSet<String> = fs::read_dir("/proc/self/fd").into_iter().flatten().flatten().filter_map(|f| fs::read_link(f.path()).ok()?.to_str()?.strip_prefix("socket:[")?.strip_suffix(']').map(String::from)).collect();
    for f in ["tcp", "tcp6", "udp", "udp6"] { let mut n: BTreeMap<String, u32> = BTreeMap::new(); for l in lee(format!("/proc/self/net/{f}")).lines().skip(1) { let c: Vec<&str> = l.split_whitespace().collect(); if c.len() < 10 || !mios.contains(c[9]) { continue } *n.entry(format!("puerto {} estado {} colas {} reloj {}", c[2].rsplit(':').next().and_then(|p| u32::from_str_radix(p, 16).ok()).unwrap_or(0), c[3], c[4], c[5].split(':').next().unwrap_or(""))).or_default() += 1; } for (k, n) in n { let _ = writeln!(t, "conexión {f}: {n} × {k}"); } }
}
