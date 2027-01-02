//! Traducir páginas sin salir del equipo, con los modelos pequeños que usa Firefox.
//! Lo hace otro proceso (este mismo programa, con la orden `traducir`), con poca prioridad: se va en cuanto no hace falta y devuelve su memoria.
//! El texto de la página lo recoge y lo coloca `traduce.js`. Aquí se reparte lo traducido entre los trozos (enlaces, negritas) de donde salió.
use fxtranslate::{engine::Engine, segment::{IcuSegmenter, Segmenter, MAX_SOURCE_TOKENS}};
use serde_json::{json, Value};
use std::{collections::HashMap, fs, io::{BufRead, Read, Write}, ops::Range, path::{Path, PathBuf}, process::{Child, ChildStdin, Command, Stdio}, sync::{Mutex, atomic::{AtomicUsize, Ordering::Relaxed}}};

/// Un trozo de texto de la página. `alto`: cuál de los hijos del párrafo lo lleva; `suyo`: ese hijo es un enlace, una negrita…, que no se puede partir.
#[derive(Clone)] struct Trozo { t: String, alto: usize, suyo: bool, fijo: bool }
/// Una palabra traducida, con el espacio que la separa de la anterior, y de qué byte del original sale.
#[derive(Debug, Clone)] struct Palabra { t: String, de: usize }

fn letras(t: &str) -> bool { t.chars().any(char::is_alphabetic) }
/// Lo que el modelo no tiene en su vocabulario sale como `<0x5F>`, byte a byte.
fn bytes(t: &str) -> String {
    if !t.contains("<0x") { return t.into() } let mut o: Vec<u8> = vec![]; let mut r = t;
    while !r.is_empty() { if let Some(h) = r.strip_prefix("<0x").filter(|h| h.get(2..3) == Some(">")).and_then(|h| u8::from_str_radix(&h[..2], 16).ok()) { o.push(h); r = &r[6..] } else { let n = r.chars().next().map_or(1, char::len_utf8); o.extend(&r.as_bytes()[..n]); r = &r[n..] } }
    String::from_utf8_lossy(&o).replace('\u{fffd}', "")
}
/// De posiciones en UTF-16 a bytes.
fn posiciones(t: &str) -> Vec<usize> { let mut v = vec![]; for (i, c) in t.char_indices() { for _ in 0..c.len_utf16() { v.push(i) } } v.push(t.len()); v }

/// Una frase. Si no cabe de una vez en el modelo, se parte por la coma o el espacio más cercano al medio.
fn frase(e: &Engine, s: &str) -> Vec<Palabra> {
    if s.len() > MAX_SOURCE_TOKENS && e.src_ids(s).len() > MAX_SOURCE_TOKENS {
        let m = s.len() / 2; let cerca = |f: &dyn Fn(char) -> bool| s.char_indices().filter(|(i, c)| *i > 0 && f(*c)).map(|(i, c)| i + c.len_utf8()).filter(|i| *i < s.len()).min_by_key(|i| i.abs_diff(m));
        let k = cerca(&|c| matches!(c, ',' | ';' | ':' | '、' | '，')).filter(|i| i.abs_diff(m) < s.len() / 4).or_else(|| cerca(&char::is_whitespace)).or_else(|| cerca(&|_| true)); let Some(k) = k else { return vec![] };
        let (a, b) = s.split_at(k); let (ta, tb) = (a.trim_end(), b.trim_start()); if ta.is_empty() || tb.is_empty() { return vec![] } let d = s.len() - tb.len(); let mut v = frase(e, ta); let espacio = ta.len() < d; v.extend(frase(e, tb).into_iter().enumerate().map(|(i, p)| Palabra { t: if i == 0 && espacio { format!(" {}", p.t) } else { p.t }, de: p.de + d })); return v;
    }
    let a = e.translate_aligned(s); let pt = posiciones(&a.target_text);
    // Lo que el modelo ha leído lleva una marca delante y puede tener alguna letra de más o de menos.
    let sobra = usize::from(a.source_normalized.starts_with('\u{2581}') || a.source_normalized.starts_with(' ')); let largo = a.source_normalized.encode_utf16().count().saturating_sub(sobra).max(1); let ps = posiciones(s); let original = |u: usize| ps[((u.saturating_sub(sobra)) * (ps.len() - 1) / largo).min(ps.len() - 1)];
    let mut v: Vec<(String, Vec<f32>)> = vec![]; let mut puntos = false;
    for (t, al) in a.target_tokens.iter().zip(&a.alignments) {
        let x = &a.target_text[pt[t.begin.min(pt.len() - 1)]..pt[t.end.min(pt.len() - 1)]]; if x.is_empty() { continue }
        let p = !x.starts_with("<0x") && x.trim().chars().all(|c| !c.is_alphanumeric()) && !x.trim().is_empty();
        if v.is_empty() || x.starts_with(' ') || p != puntos { v.push((x.into(), al.clone())) } else if let Some(u) = v.last_mut() { u.0 += x; for (a, b) in u.1.iter_mut().zip(al) { *a += b } } puntos = p;
    }
    let n = a.source_tokens.len().saturating_sub(1); // La última es el final de la frase, que no es de nadie.
    v.into_iter().map(|(t, al)| { let k = al.iter().take(n).enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |x| x.0); let b = a.source_tokens.get(k).map_or(0, |x| original(x.begin)); let b = b + s[b..].len() - s[b..].trim_start().len(); Palabra { t: bytes(&t), de: b.min(s.len()) } }).collect()
}
fn paso(e: &Engine, s: &str) -> Vec<Palabra> {
    let mut v: Vec<Palabra> = vec![]; let mut fin = 0;
    for f in IcuSegmenter::new().sentences(s) { let t = &s[f.start..f.end]; let junto = f.start == fin; fin = f.end; let w = if letras(t) { frase(e, t) } else { vec![Palabra { t: t.into(), de: 0 }] }; let primera = v.is_empty(); v.extend(w.into_iter().enumerate().map(|(i, p)| Palabra { t: if i == 0 { let t = p.t.trim_start(); if primera || junto && !t.is_ascii() { t.into() } else { format!(" {t}") } } else { p.t }, de: p.de + f.start })); }
    v
}
/// Por uno o dos modelos: del francés al español se pasa por el inglés.
fn traducir(m: &[Engine], s: &str) -> Vec<Palabra> {
    let mut v = paso(&m[0], s);
    for e in &m[1..] { if let Some(x) = suelta(&texto(&v)) { return vec![Palabra { t: x.1.into(), de: 0 }] } let mut t = String::new(); let mut donde: Vec<(Range<usize>, usize)> = vec![]; for p in &v { let i = t.len(); t += &p.t; donde.push((i..t.len(), p.de)) } v = paso(e, &t); for p in &mut v { p.de = donde.iter().find(|d| d.0.contains(&p.de)).or(donde.last()).map_or(0, |d| d.1) } }
    v
}
fn texto(v: &[Palabra]) -> String { v.iter().map(|p| p.t.as_str()).collect() }
/// Palabras sueltas de los menús, que sin nada alrededor el modelo no acierta.
const SUELTAS: [(&str, &str); 22] = [("home", "Inicio"), ("about", "Acerca de"), ("about us", "Quiénes somos"), ("more", "Más"), ("log in", "Iniciar sesión"), ("login", "Iniciar sesión"), ("sign in", "Iniciar sesión"), ("sign up", "Registrarse"), ("log out", "Cerrar sesión"), ("sign out", "Cerrar sesión"), ("save", "Guardar"), ("share", "Compartir"), ("close", "Cerrar"), ("back", "Atrás"), ("next", "Siguiente"), ("previous", "Anterior"), ("settings", "Ajustes"), ("search", "Buscar"), ("submit", "Enviar"), ("issues", "Incidencias"), ("release", "Versión"), ("releases", "Versiones")];
static MENUS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn suelta(t: &str) -> Option<&'static (&'static str, &'static str)> { SUELTAS.iter().find(|x| MENUS.load(Relaxed) && x.0.eq_ignore_ascii_case(t.trim())) }
/// Con los espacios de alrededor del original.
fn solo(m: &[Engine], t: &str) -> String { let c = t.trim(); if !letras(c) { return t.into() } let i = t.len() - t.trim_start().len(); let junto = c.split_whitespace().collect::<Vec<_>>().join(" "); if m.len() == 1 && let Some(x) = suelta(&junto) { return format!("{}{}{}", &t[..i], x.1, &t[i + c.len()..]) } format!("{}{}{}", &t[..i], texto(&traducir(m, &junto)).trim(), &t[i + c.len()..]) }

/// A cada trozo, lo suyo y en el orden de la traducción: «red <a>car</a>» es «<a>coche</a> rojo».
fn repartir(v: &[Palabra], de_quien: &dyn Fn(usize) -> usize, h: &[Trozo]) -> Option<Vec<(usize, String)>> {
    let mut q: Vec<usize> = v.iter().map(|p| de_quien(p.de)).collect(); if q.is_empty() { return None }
    // Un enlace no se puede partir en dos: se queda con su parte más larga, y lo demás pasa a lo que tenga al lado.
    let mut altos: Vec<usize> = h.iter().filter(|t| t.suyo).map(|t| t.alto).collect(); altos.dedup();
    for a in altos {
        let mut partes: Vec<Range<usize>> = vec![]; for (i, k) in q.iter().enumerate() { if h[*k].alto == a { match partes.last_mut() { Some(r) if r.end == i => r.end = i + 1, _ => partes.push(i..i + 1) } } }
        // Una palabra suelta en medio («del») no lo parte.
        let mut j = 1; while j < partes.len() { if partes[j].start - partes[j - 1].end == 1 && partes[j].len() + partes[j - 1].len() > 2 { let m = partes[j - 1].end; q[m] = q[m - 1]; partes[j - 1].end = partes[j].end; partes.remove(j); } else { j += 1 } }
        let Some(mejor) = partes.iter().max_by_key(|r| v[(*r).clone()].iter().map(|p| p.t.len()).sum::<usize>()).cloned() else { continue };
        for r in partes { if r == mejor { continue } for i in r.clone() { q[i] = if i > 0 && h[q[i - 1]].alto != a { q[i - 1] } else { q[r.end..].iter().copied().find(|k| h[*k].alto != a)? } } }
    }
    // Dentro de uno con varios trozos, el orden no cambia: se busca el corte que menos palabras mueva.
    let mut i = 0; while i < q.len() {
        let a = h[q[i]].alto; let mut j = i; while j < q.len() && h[q[j]].alto == a { j += 1 } let hojas: Vec<usize> = (0..h.len()).filter(|k| h[*k].alto == a && !h[*k].t.trim().is_empty()).collect();
        if h[q[i]].suyo && hojas.len() > 1 {
            let n = j - i; let l = hojas.len(); let mut c = vec![vec![(0u32, 0usize); l]; n];
            for w in 0..n { let mut mejor = (u32::MAX, 0); for x in 0..l { let antes = if w == 0 { 0 } else { c[w - 1][x].0 }; if antes < mejor.0 { mejor = (antes, x) } c[w][x] = (mejor.0 + u32::from(q[i + w] != hojas[x]), mejor.1) } }
            let mut x = (0..l).min_by_key(|x| c[n - 1][*x].0).unwrap(); for w in (0..n).rev() { let p = c[w][x].1; q[i + w] = hojas[x]; x = p }
        }
        i = j;
    }
    let mut o: Vec<(usize, String)> = vec![]; for (p, k) in v.iter().zip(&q) { match o.last_mut() { Some(u) if u.0 == *k => u.1 += &p.t, _ => o.push((*k, p.t.clone())) } }
    // Un enlace sin nada no se vería: mejor trozo a trozo.
    if h.iter().filter(|t| t.suyo && letras(&t.t)).any(|t| !o.iter().any(|x| h[x.0].alto == t.alto && !x.1.trim().is_empty())) { return None }
    // El espacio que separa va fuera del enlace, no dentro.
    let mut huecos: Vec<usize> = (0..h.len()).filter(|k| !h[*k].suyo && h[*k].t.trim().is_empty() && !h[*k].t.is_empty() && !q.contains(k)).rev().collect(); let mut r: Vec<(usize, String)> = vec![];
    for (k, t) in o { let t = if h[k].suyo && t.starts_with(' ') && !r.is_empty() { let fuera = r.last().is_some_and(|u| !h[u.0].suyo); if fuera { r.last_mut().unwrap().1.push(' ') } else if let Some(x) = huecos.pop() { r.push((x, " ".into())) } else { r.last_mut().unwrap().1.push(' ') } t.trim_start().into() } else { t }; r.push((k, t)) }
    Some(r)
}
fn unidad(m: &[Engine], h: &[Trozo]) -> Vec<(usize, String)> {
    let aparte = || h.iter().enumerate().map(|(i, t)| (i, if t.fijo { t.t.clone() } else { solo(m, &t.t) })).collect::<Vec<_>>();
    if h.iter().filter(|t| letras(&t.t)).count() < 2 && h.iter().all(|t| t.t.trim().is_empty() || letras(&t.t)) { return aparte() }
    // Todo junto, sin los espacios que sobran, y de quién es cada byte.
    let mut s = String::new(); let mut de: Vec<(usize, usize)> = vec![]; for (i, t) in h.iter().enumerate() { let mut nuevo = true; for c in t.t.chars() { if c.is_whitespace() { if s.is_empty() || s.ends_with(' ') { continue } if nuevo { de.push((s.len(), i)); nuevo = false } s.push(' ') } else { if nuevo { de.push((s.len(), i)); nuevo = false } s.push(c) } } }
    let s = s.trim_end(); let quien = |b: usize| de[de.partition_point(|d| d.0 <= b).saturating_sub(1)].1;
    let Some(mut r) = repartir(&traducir(m, s), &quien, h) else { return aparte() };
    if h[0].t.starts_with(char::is_whitespace) && let Some(x) = r.first_mut() { x.1.insert(0, ' ') } if h.last().is_some_and(|t| t.t.ends_with(char::is_whitespace)) && let Some(x) = r.last_mut() { x.1.push(' ') } r
}

/// Prepara lo que se ha bajado la primera vez: viene comprimido.
fn preparar(d: &Path) -> Result<(), String> {
    for n in ["model", "vocab", "lex"] {
        let (fin, gz) = (d.join(n), d.join(format!("{n}.gz"))); if fin.exists() { continue } let f = fs::File::open(&gz).map_err(|e| format!("{}: {e}", gz.display()))?;
        let mut v = vec![]; flate2::read::GzDecoder::new(f).take(300 << 20).read_to_end(&mut v).map_err(|e| { let _ = fs::remove_file(&gz); format!("{n}: {e}") })?;
        // Tiene que ser exactamente el que se eligió.
        if let Ok(h) = fs::read_to_string(d.join("suma")) && n == "model" { use aws_lc_rs::digest; let s: String = digest::digest(&digest::SHA256, &v).as_ref().iter().map(|b| format!("{b:02x}")).collect(); if s != h.trim() { let _ = fs::remove_file(&gz); return Err("el modelo no es el esperado".into()) } }
        let t = d.join(format!("{n}.{}", std::process::id())); fs::write(&t, &v).and_then(|()| fs::rename(&t, &fin)).map_err(|e| e.to_string())?; let _ = fs::remove_file(&gz);
    }
    Ok(())
}
fn motor(d: &Path) -> Result<Engine, String> { preparar(d)?; let e = Engine::load_mmapped(&d.join("model"), &d.join("vocab"), &d.join("vocab"))?; Ok(match fs::read(d.join("lex")) { Ok(l) => e.with_shortlist_bytes(&l), Err(_) => e }) }
fn leer(v: &Value) -> Vec<Trozo> { v.as_array().into_iter().flatten().map(|t| { let n = |i: usize| t[i].as_u64().unwrap_or(0) as usize; Trozo { t: t[0].as_str().unwrap_or("").into(), alto: n(1), suyo: n(2) == 1, fijo: n(3) == 1 } }).collect() }

/// El proceso que traduce: una línea por cada tanda, y otra de vuelta.
pub fn ayudante(d: &[String]) -> i32 {
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10); libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL); }
    let m: Result<Vec<Engine>, String> = d.iter().map(|d| motor(Path::new(d))).collect(); let m = match m { Ok(m) if !m.is_empty() => m, Ok(_) => return 2, Err(e) => { eprintln!("motor-web: traducir: {e}"); return 1 } };
    MENUS.store(d.last().is_some_and(|d| Path::new(d).file_name().is_some_and(|n| n == "en-es")), Relaxed); println!("listo"); let hilos = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4); let mut ya: HashMap<String, Value> = HashMap::new();
    for l in std::io::stdin().lock().lines() {
        let Ok(l) = l else { break }; let Ok(v) = serde_json::from_str::<Value>(&l) else { continue }; let u: Vec<(Value, String, Vec<Trozo>)> = v.as_array().into_iter().flatten().map(|x| (x[0].clone(), x[1].to_string(), leer(&x[1]))).collect();
        let faltan: Vec<usize> = (0..u.len()).filter(|i| !ya.contains_key(&u[*i].1)).collect(); let sig = AtomicUsize::new(0); let hechas = Mutex::new(vec![]); let (m, u_, f) = (&m, &u, &faltan);
        std::thread::scope(|s| for _ in 0..hilos.min(faltan.len()) { s.spawn(|| while let Some(i) = f.get(sig.fetch_add(1, Relaxed)) { let r = if u_[*i].2.is_empty() { vec![] } else { unidad(m, &u_[*i].2) }; hechas.lock().unwrap().push((*i, json!(r))) }); });
        if ya.len() > 20_000 { ya.clear() } for (i, r) in hechas.into_inner().unwrap() { ya.insert(u[i].1.clone(), r); }
        let r: Vec<Value> = u.iter().map(|x| json!([x.0, ya.get(&x.1)])).collect(); if writeln!(std::io::stdout(), "{}", Value::from(r)).is_err() { break }
    }
    0
}

/// El ayudante, visto desde el motor.
pub struct Ayudante { hijo: Child, entra: ChildStdin, pub par: Vec<PathBuf> }
impl Ayudante {
    /// `dice`: cada línea que contesta; nada cuando se va.
    pub fn nuevo(par: Vec<PathBuf>, mut dice: impl FnMut(Option<String>) + Send + 'static) -> std::io::Result<Self> {
        // El paquete trae su propio cargador y es él quien nos arranca: se repite lo mismo, menos lo que es para el motor.
        let o: Vec<String> = fs::read("/proc/self/cmdline")?.split(|b| *b == 0).map(|x| String::from_utf8_lossy(x).into_owned()).collect(); let o = &o[..o.len().saturating_sub(std::env::args().count())]; let (p, resto) = o.split_first().ok_or(std::io::ErrorKind::NotFound)?;
        let mut c = Command::new(p); c.args(resto).arg("traducir").args(&par).stdin(Stdio::piped()).stdout(Stdio::piped()); let mut hijo = c.spawn()?; let (entra, sale) = (hijo.stdin.take().unwrap(), hijo.stdout.take().unwrap());
        std::thread::Builder::new().name("traduce".into()).spawn(move || { for l in std::io::BufReader::new(sale).lines() { let Ok(l) = l else { break }; dice(Some(l)) } dice(None) })?; Ok(Self { hijo, entra, par })
    }
    pub fn pide(&mut self, l: &str) -> bool { self.entra.write_all(l.as_bytes()).and_then(|()| self.entra.write_all(b"\n")).is_ok() }
}
impl Drop for Ayudante { fn drop(&mut self) { let _ = self.hijo.kill(); let _ = self.hijo.wait(); } }

/// El idioma de una página, con las dos letras de siempre: por lo que dice, y si es poco, por lo que la página cuenta de sí misma.
pub fn idioma(muestra: &str) -> Option<String> {
    let v: Value = serde_json::from_str(muestra).ok()?; let (dice, t) = (v[0].as_str()?, v[1].as_str()?); let dice: String = dice.split(['-', '_']).next().unwrap_or("").to_lowercase(); let dice = Some(dice).filter(|d| (2..4).contains(&d.len()));
    if t.chars().filter(|c| c.is_alphabetic()).count() < 40 { return dice.filter(|_| letras(t)) }
    use whatlang::Lang::*; let i = whatlang::detect(t)?;
    let c = match i.lang() { Eng => "en", Spa => "es", Fra => "fr", Deu => "de", Ita => "it", Por => "pt", Cat => "ca", Nld => "nl", Pol => "pl", Rus => "ru", Ukr => "uk", Ron => "ro", Cmn => "zh", Jpn => "ja", Kor => "ko", Ara => "ar", Tur => "tr", Swe => "sv", Dan => "da", Nob => "nb", Fin => "fi", Ces => "cs", Slk => "sk", Slv => "sl", Hun => "hu", Ell => "el", Bul => "bg", Hrv => "hr", Srp => "sr", Heb => "he", Hin => "hi", Tha => "th", Vie => "vi", Ind => "id", Est => "et", Lit => "lt", Lav => "lv", Pes => "fa", _ => "" };
    // Si no está seguro, y la página dice otra cosa, se cree a la página.
    if !i.is_reliable() || c.is_empty() { dice } else { Some(c.into()) }
}

#[cfg(test)] mod pruebas {
    use super::*;
    fn h(l: &[(&str, usize, bool)]) -> Vec<Trozo> { l.iter().map(|x| Trozo { t: x.0.into(), alto: x.1, suyo: x.2, fijo: false }).collect() }
    fn p(l: &[(&str, usize)]) -> Vec<Palabra> { l.iter().map(|x| Palabra { t: x.0.into(), de: x.1 }).collect() }
    #[test] fn reparto() {
        // «The red <a>car</a>.»
        let t = h(&[("The red ", 0, false), ("car", 1, true), (".", 2, false)]); let q = |b: usize| if b < 8 { 0 } else if b < 11 { 1 } else { 2 };
        assert_eq!(repartir(&p(&[("El", 0), (" coche", 8), (" rojo", 4), (".", 11)]), &q, &t), Some(vec![(0, "El ".into()), (1, "coche".into()), (0, " rojo".into()), (2, ".".into())]));
        // Partido en dos: se queda junto.
        assert_eq!(repartir(&p(&[("coche", 8), (" muy", 0), (" bueno", 4), (" c", 8)]), &q, &t).unwrap()[0].0, 1);
        // Dos enlaces seguidos conservan el espacio de en medio.
        let t = h(&[("A", 0, true), (" ", 1, false), ("B", 2, true)]); assert_eq!(repartir(&p(&[("Uno", 0), (" Dos", 2)]), &|b| b, &t), Some(vec![(0, "Uno".into()), (1, " ".into()), (2, "Dos".into())]));
        assert_eq!(repartir(&p(&[("Uno", 0)]), &|b| b, &t), None);
    }
    #[test] fn letras_raras() { assert_eq!(bytes("load<0x5F>x <0xC3><0xB1>"), "load_x ñ"); assert_eq!(bytes("<0xZZ>"), "<0xZZ>"); }
    #[test] fn idiomas() {
        assert_eq!(idioma(r#"["es","This page will guide you through the installation process and provide recommendations for your computer"]"#).as_deref(), Some("en")); assert_eq!(idioma(r#"["en-US","Hello"]"#).as_deref(), Some("en")); assert_eq!(idioma(r#"["","123"]"#), None);
        assert_eq!(idioma(r#"["en","El navegador ya traduce las páginas que están en otros idiomas sin mandar nada fuera del ordenador de cada uno"]"#).as_deref(), Some("es"));
    }
}
