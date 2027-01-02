//! Las descargas: Servo entrega el fichero a trozos y aquí se guarda en la carpeta Descargas.
use std::{collections::HashMap, fs, io::Write, path::{Path, PathBuf}, time::{Duration, Instant}};

/// Por qué se ha parado una descarga. Lo cuenta la ventana, que es quien sabe el idioma: aquí van solo las claves.
#[derive(Clone, Debug, PartialEq)] pub enum Motivo { /** La ha parado la persona. */ Pausa, /** Se ha perdido la conexión. */ Corte, /** El servidor contesta con un error. */ Estado(u16), /** No se puede escribir en el disco. */ Disco(String), /** El navegador se cerró a medias. */ Cierre }
impl Motivo { pub fn clave(&self) -> String { match self { Self::Pausa => "pausa".into(), Self::Corte => "corte".into(), Self::Estado(n) => format!("estado {n}"), Self::Disco(e) => format!("disco {e}"), Self::Cierre => "cierre".into() } } }
/// De dónde viene el fichero, para poder pedir otra vez lo que falta.
#[derive(Clone, Default, Debug, PartialEq)] pub struct Origen { pub url: String, /** La del enlace, antes de las vueltas que dé: la última suele caducar. No hay si no se puede repetir la petición. */ pub primera: Option<String>, /** Lo que identifica a esta versión del fichero. Sin ello no se pueden juntar los trozos. */ pub marca: Option<String>, pub total: u64 }
/// Lo que hay que pedir para seguir con una descarga.
#[derive(Debug, PartialEq)] pub struct Peticion { pub n: u64, pub url: String, pub desde: u64, pub marca: Option<String> }
struct Bajada<I> { n: u64, id: Option<I>, f: Option<fs::File>, parte: PathBuf, ruta: PathBuf, bajado: u64, visto: Instant, de: Origen, /** El papel con lo que hace falta para seguir otro día. Mientras es nuestro, está cerrado con llave. */ papel: Option<(PathBuf, fs::File)>, parada: Option<Motivo>, /** Cuándo se vuelve a intentar sin que nadie lo pida. */ luego: Option<Instant>, fallos: u32, /** Lo que llevaba en el último corte. */ corte: u64, /** Ya se ha probado con la dirección del enlace. */ vuelta: bool, /** La última vez que llegó algo. */ latido: Instant }
pub struct Bajadas<I> { carpeta: PathBuf, /** Dónde se guardan los papeles. Una ventana privada no los tiene. */ papeles: Option<PathBuf>, v: HashMap<u64, Bajada<I>>, n: u64 }
/// Lo que hay que contarle a la ventana.
#[derive(Debug, PartialEq)] pub enum Noticia { Empieza(u64, PathBuf), Va(u64, u64), Acaba(u64, PathBuf), Falla(u64, Motivo), /** Se queda a medias: por qué, y en cuántos segundos se vuelve a intentar sola. */ Para(u64, Motivo, Option<u64>), /** El servidor la manda desde el principio. */ DeNuevo(u64) }
/// Lo que se espera antes de cada intento cuando no llega nada.
const ESPERAS: [u64; 8] = [1, 3, 8, 15, 30, 60, 120, 300];
/// Una wifi que se va no avisa: si en este tiempo no llega nada, la conexión está muerta aunque siga abierta.
const CALLADA: Duration = Duration::from_secs(45);

fn hexa(t: &str) -> Vec<u8> {
    let (b, mut o, mut i) = (t.as_bytes(), vec![], 0);
    while i < b.len() { if b[i] == b'%' && let Some(x) = t.get(i + 1..i + 3).and_then(|x| u8::from_str_radix(x, 16).ok()) { o.push(x); i += 3 } else { o.push(b[i]); i += 1 } }
    o
}
/// El nombre que propone el servidor en `Content-Disposition`.
fn del_servidor(c: &str) -> Option<String> {
    // Se parte por los puntos y coma que no van entre comillas.
    let (mut v, mut x, mut dentro, mut escapa) = (vec![], String::new(), false, false);
    for l in c.chars() { if escapa { x.push(l); escapa = false; continue } match l { '\\' if dentro => escapa = true, '"' => dentro = !dentro, ';' if !dentro => v.push(std::mem::take(&mut x)), l => x.push(l) } }
    v.push(x); let mut simple = None;
    for p in v.iter().skip(1) {
        let Some((k, w)) = p.split_once('=') else { continue }; let w = w.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "filename*" => { let mut t = w.splitn(3, '\''); let (j, _, w) = (t.next().unwrap_or(""), t.next(), t.next().unwrap_or("")); let b = hexa(w); let s = if j.eq_ignore_ascii_case("iso-8859-1") { b.iter().map(|b| *b as char).collect() } else { String::from_utf8_lossy(&b).into_owned() }; if !s.is_empty() { return Some(s) } }
            "filename" if !w.is_empty() => simple = Some(if w.contains('%') { String::from_utf8(hexa(w)).unwrap_or(w.into()) } else { w.into() }),
            _ => {}
        }
    }
    simple
}
fn extension(tipo: &str) -> Option<&'static str> {
    Some(match tipo.split(';').next()?.trim().to_ascii_lowercase().as_str() { "application/pdf" => "pdf", "application/zip" => "zip", "application/gzip" | "application/x-gzip" => "gz", "application/json" => "json", "application/epub+zip" => "epub", "text/plain" => "txt", "text/html" => "html", "text/csv" => "csv", "text/calendar" => "ics", "image/png" => "png", "image/jpeg" => "jpg", "image/gif" => "gif", "image/webp" => "webp", "image/svg+xml" => "svg", "video/mp4" => "mp4", "video/webm" => "webm", "audio/mpeg" => "mp3", "audio/ogg" => "ogg", "application/x-bittorrent" => "torrent", "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx", "application/msword" => "doc", "application/vnd.ms-excel" => "xls", _ => return None })
}
/// El mismo nombre con un número detrás: `a (1).txt`. El 0 es el nombre tal cual.
fn numerado(r: &Path, i: usize) -> PathBuf { if i == 0 { return r.into() } r.with_file_name(format!("{} ({i}){}", r.file_stem().unwrap_or_default().to_string_lossy(), r.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default())) }
/// Un nombre de fichero que no puede salirse de la carpeta ni quedar escondido.
pub fn nombre(servidor: Option<&str>, pagina: Option<&str>, url: &url::Url, tipo: Option<&str>) -> String {
    let de_url = || if matches!(url.scheme(), "blob" | "data") { None } else { url.path_segments()?.next_back().filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(&hexa(s)).into_owned()) };
    let n = servidor.and_then(del_servidor).or_else(|| pagina.map(String::from)).filter(|n| !n.trim().is_empty()).or_else(de_url).unwrap_or_default();
    let n: String = n.chars().map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') { '_' } else { c }).collect();
    let mut n = n.trim().trim_start_matches('.').trim().to_string(); if n.is_empty() { n = "descarga".into() }
    if Path::new(&n).extension().is_none() && let Some(e) = tipo.and_then(extension) { n = format!("{n}.{e}") }
    // Los nombres de fichero tienen un límite de 255 bytes; se conserva la extensión.
    if n.len() > 180 { let e = Path::new(&n).extension().and_then(|e| e.to_str()).filter(|e| e.len() < 12).map(|e| format!(".{e}")).unwrap_or_default(); let mut k = 180 - e.len(); while !n.is_char_boundary(k) { k -= 1 } n.truncate(k); n += &e }
    n
}
/// Si con esto se sabe seguir, lo que falta se pide solo. Un servidor que dice «demasiadas peticiones» necesita que se le deje en paz un rato.
fn espera(m: &Motivo, fallos: u32, hay_marca: bool) -> Option<u64> {
    let e = *ESPERAS.get(fallos as usize)?; if !hay_marca && fallos > 1 { return None }
    match m { Motivo::Corte => Some(e), Motivo::Estado(408 | 425 | 429 | 500..=504) => Some(e.max(15)), _ => None }
}
fn una(t: &str) -> String { t.replace(['\n', '\r'], " ") }
impl<I: PartialEq + Copy> Bajada<I> {
    fn apuntar(&mut self, m: &Motivo) {
        use std::io::Seek; let Some((_, f)) = &mut self.papel else { return }; let o = |x: &Option<String>| x.as_deref().map(una).unwrap_or_default();
        let t = format!("{}\n{}\n{}\n{}\n{}\n{}\n{}\n", self.parte.display(), self.ruta.display(), una(&self.de.url), o(&self.de.primera), o(&self.de.marca), self.de.total, m.clave());
        let _ = f.set_len(0).and_then(|()| f.rewind()).and_then(|()| f.write_all(t.as_bytes()));
    }
    fn tirar(self) -> Option<I> { let _ = fs::remove_file(&self.parte); if let Some((r, _)) = &self.papel { let _ = fs::remove_file(r); } self.id }
    /// La deja a medias, con lo que lleve a salvo en el disco.
    fn dejar(&mut self, m: Motivo) -> Noticia {
        if let Some(f) = self.f.take() { let _ = f.sync_all(); } self.id = None; if self.bajado >= self.corte + (1 << 20) { self.fallos = 0; self.vuelta = false } self.corte = self.bajado;
        // La dirección a la que llevó el enlace puede haber caducado: entonces se vuelve a pasar por el enlace.
        let otra = matches!(m, Motivo::Estado(400..=410)) && !matches!(m, Motivo::Estado(408)) && !self.vuelta && self.de.primera.as_ref().is_some_and(|p| *p != self.de.url);
        if otra { self.vuelta = true; self.de.url = self.de.primera.clone().unwrap_or_default() }
        let s = if otra { Some(0) } else { espera(&m, self.fallos, self.de.marca.is_some()) }; if !otra { self.fallos += 1 }
        self.luego = s.map(|s| Instant::now() + Duration::from_secs(s)); self.apuntar(&m); self.parada = Some(m.clone()); Noticia::Para(self.n, m, s)
    }
}
impl<I: PartialEq + Copy> Bajadas<I> {
    pub fn nueva(carpeta: PathBuf, papeles: Option<PathBuf>) -> Self { if let Some(p) = &papeles { let _ = fs::create_dir_all(p); } Self { carpeta, papeles, v: HashMap::new(), n: 0 } }
    /// Las que dejó a medias un navegador que ya no está. Las de otra ventana abierta tienen su papel cerrado con llave.
    pub fn recoger(&mut self) -> Vec<(u64, PathBuf, u64, u64, String)> {
        let mut r = vec![]; let Some(p) = &self.papeles else { return r }; let mut v: Vec<_> = fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect(); v.sort();
        for p in v {
            let Ok(f) = fs::File::options().read(true).write(true).open(&p) else { continue }; if f.try_lock().is_err() { continue }
            let t = fs::read_to_string(&p).unwrap_or_default(); let l: Vec<&str> = t.lines().collect(); let o = |i: usize| l.get(i).filter(|x| !x.is_empty()).map(|x| x.to_string());
            let (Some(parte), Some(ruta), Some(url), Some(primera), true) = (o(0).map(PathBuf::from), o(1).map(PathBuf::from), o(2), o(3), l.len() > 6) else { let _ = fs::remove_file(&p); continue };
            // Si la persona ha borrado lo que había, no queda nada que seguir.
            let Ok(m) = fs::symlink_metadata(&parte).and_then(|m| if m.is_file() { Ok(m) } else { Err(std::io::ErrorKind::Other.into()) }) else { let _ = fs::remove_file(&p); continue };
            self.n += 1; let n = self.n; let total = l[5].parse().unwrap_or(0); let clave = if l[6].is_empty() { "cierre" } else { l[6] }.to_string(); r.push((n, ruta.clone(), m.len(), total, clave));
            self.v.insert(n, Bajada { n, id: None, f: None, parte, ruta, bajado: m.len(), visto: Instant::now(), de: Origen { url, primera: Some(primera), marca: o(4), total }, papel: Some((p, f)), parada: Some(Motivo::Cierre), luego: None, fallos: 0, corte: m.len(), vuelta: false, latido: Instant::now() });
        }
        r
    }
    fn papel(&self, n: u64) -> Option<(PathBuf, fs::File)> {
        let d = self.papeles.as_ref()?; let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_micros();
        let p = d.join(format!("{t}-{}-{n}", std::process::id())); let f = std::os::unix::fs::OpenOptionsExt::mode(fs::File::options().write(true).create_new(true), 0o600).open(&p).ok()?; f.try_lock().ok()?; Some((p, f))
    }
    pub fn empieza(&mut self, id: I, nombre: &str, de: Origen) -> Noticia {
        self.n += 1; let n = self.n; let _ = fs::create_dir_all(&self.carpeta);
        for i in 0..10000 {
            let ruta = numerado(&self.carpeta.join(nombre), i); if ruta.symlink_metadata().is_ok() { continue }
            let parte = PathBuf::from(format!("{}.parte", ruta.display()));
            match fs::File::options().write(true).create_new(true).open(&parte) {
                Ok(f) => { let papel = de.primera.is_some().then(|| self.papel(n)).flatten(); let mut b = Bajada { n, id: Some(id), f: Some(f), parte, ruta: ruta.clone(), bajado: 0, visto: Instant::now(), de, papel, parada: None, luego: None, fallos: 0, corte: 0, vuelta: false, latido: Instant::now() }; b.apuntar(&Motivo::Cierre); self.v.insert(n, b); return Noticia::Empieza(n, ruta) }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Noticia::Falla(n, Motivo::Disco(e.to_string())),
            }
        }
        Noticia::Falla(n, Motivo::Disco("File exists".into()))
    }
    fn cual(&mut self, id: I) -> Option<&mut Bajada<I>> { self.v.values_mut().find(|b| b.id == Some(id)) }
    /// Ha llegado la respuesta a lo que se pidió para seguir. Da `None` si no era de ninguna que ya estuviera.
    pub fn sigue(&mut self, id: I, desde: u64, mut de: Origen) -> Option<Noticia> {
        use std::io::{Seek, SeekFrom}; let b = self.cual(id)?; if b.f.is_some() { return Some(b.dejar(Motivo::Corte)) } let nuevo = desde == 0 && b.bajado > 0;
        if desde != 0 && desde != b.bajado { return Some(b.dejar(Motivo::Corte)) }
        match fs::File::options().write(true).open(&b.parte).and_then(|mut f| { f.set_len(desde)?; f.seek(SeekFrom::Start(desde))?; Ok(f) }) { Ok(f) => b.f = Some(f), Err(e) => return Some(b.dejar(Motivo::Disco(e.to_string()))) }
        de.primera = b.de.primera.clone().or(de.primera); if desde > 0 { de.marca = de.marca.or(b.de.marca.clone()); if de.total == 0 { de.total = b.de.total } }
        b.de = de; b.bajado = desde; b.corte = desde; b.parada = None; b.luego = None; b.apuntar(&Motivo::Cierre); Some(if nuevo { Noticia::DeNuevo(b.n) } else { Noticia::Va(b.n, b.bajado) })
    }
    pub fn total(&self, n: u64) -> u64 { self.v.get(&n).map_or(0, |b| b.de.total) }
    /// Si se puede parar y seguir luego por donde iba.
    pub fn sabe_seguir(&self, n: u64) -> bool { self.v.get(&n).is_some_and(|b| b.de.primera.is_some() && b.de.marca.is_some()) }
    /// Guarda un trozo. Da `Err` con la noticia si no se ha podido, para que se corte la descarga.
    pub fn trozo(&mut self, id: I, d: &[u8]) -> Result<Option<Noticia>, Noticia> {
        let Some(b) = self.cual(id) else { return Ok(None) };
        if let Some(f) = &mut b.f && let Err(e) = f.write_all(d) {
            // Lo que llegó a escribirse a medias no cuenta: se sigue desde lo último que se sabe bueno.
            let (n, m) = (b.n, if e.kind() == std::io::ErrorKind::StorageFull { Motivo::Disco("lleno".into()) } else { Motivo::Disco(e.to_string()) }); let _ = f.set_len(b.bajado);
            if b.de.primera.is_some() { return Err(b.dejar(m)) } self.quitar(n); return Err(Noticia::Falla(n, m))
        }
        b.bajado += d.len() as u64; b.latido = Instant::now(); if b.visto.elapsed().as_millis() < 200 { return Ok(None) }
        b.visto = Instant::now(); Ok(Some(Noticia::Va(b.n, b.bajado)))
    }
    pub fn acaba(&mut self, id: I, r: Result<(), Motivo>) -> Option<Noticia> {
        let b = self.cual(id)?; let n = b.n; // Aunque digan que ha terminado, si falta algo es que se ha cortado.
        let r = if r.is_ok() && b.de.total > 0 && b.bajado < b.de.total { Err(Motivo::Corte) } else { r };
        if let Err(m) = r {
            if b.de.primera.is_none() { self.quitar(n); return Some(Noticia::Falla(n, m)) }
            if m == Motivo::Estado(416) { b.de.marca = None; b.fallos += 1; b.luego = Some(Instant::now()); b.id = None; b.parada = Some(Motivo::Corte); return Some(Noticia::Para(n, Motivo::Corte, Some(0))) }
            return Some(b.dejar(m))
        }
        let mut b = self.v.remove(&n)?; let r = b.f.take().map_or(Ok(()), |f| f.sync_all());
        // Mientras bajaba puede haber aparecido otro con ese nombre: no se pisa.
        b.ruta = (0..10000).map(|i| numerado(&b.ruta, i)).find(|r| r.symlink_metadata().is_err()).unwrap_or(b.ruta); let ruta = b.ruta.clone();
        let r = r.and_then(|()| fs::rename(&b.parte, &ruta)); b.tirar(); Some(match r { Ok(()) => Noticia::Acaba(n, ruta), Err(e) => Noticia::Falla(n, Motivo::Disco(e.to_string())) })
    }
    /// La para la persona. Devuelve su identificador, para avisar al motor.
    pub fn parar(&mut self, n: u64) -> Option<(Option<I>, Noticia)> { let b = self.v.get_mut(&n)?; if b.de.primera.is_none() || b.parada == Some(Motivo::Pausa) { return None } let i = b.id; let m = b.dejar(Motivo::Pausa); b.fallos = 0; Some((i, m)) }
    /// Lo que hay que pedir para seguir. Si lo pide la persona, los fallos de antes ya no cuentan.
    pub fn pedir(&mut self, n: u64, persona: bool) -> Option<Peticion> { let b = self.v.get_mut(&n).filter(|b| b.id.is_none())?; b.luego = None; if persona { b.fallos = 0; b.vuelta = false } Some(Peticion { n, url: b.de.url.clone(), desde: if b.de.marca.is_some() { b.bajado } else { 0 }, marca: b.de.marca.clone() }) }
    pub fn puesta(&mut self, n: u64, id: I) { if let Some(b) = self.v.get_mut(&n) { b.id = Some(id); b.latido = Instant::now() } }
    /// Las que ya toca volver a intentar, y cuánto falta para mirar otra vez.
    pub fn tocan(&self) -> (Vec<u64>, Option<Duration>) { let a = Instant::now(); let l = || self.v.values().filter(|b| b.id.is_none()).filter_map(|b| Some((b.n, b.luego?))); let c = self.v.values().filter(|b| b.id.is_some()).map(|b| b.latido + CALLADA); (l().filter(|x| x.1 <= a).map(|x| x.0).collect(), l().map(|x| x.1).filter(|t| *t > a).chain(c).map(|t| t.saturating_duration_since(a)).min()) }
    /// Las que llevan un rato sin que llegue nada. Hay que avisar al motor de que lo deje.
    pub fn calladas(&mut self) -> Vec<(I, Noticia)> {
        let v: Vec<(u64, I)> = self.v.values().filter(|b| b.latido.elapsed() >= CALLADA).filter_map(|b| Some((b.n, b.id?))).collect();
        v.into_iter().filter_map(|(n, i)| { let b = self.v.get_mut(&n)?; Some((i, if b.de.primera.is_none() { self.quitar(n); Noticia::Falla(n, Motivo::Corte) } else { b.dejar(Motivo::Corte) })) }).collect()
    }
    /// Deja una descarga y borra lo que llevara. Devuelve su identificador, para avisar al motor.
    pub fn quitar(&mut self, n: u64) -> Option<I> { self.v.remove(&n)?.tirar() }
    /// Al cerrar: lo que se puede seguir otro día se queda; lo demás se borra.
    pub fn cerrar(&mut self) { for (_, mut b) in self.v.drain() { if b.papel.is_none() { b.tirar(); } else { let m = b.parada.clone().unwrap_or(Motivo::Cierre); if let Some(f) = b.f.take() { let _ = f.sync_all(); } b.apuntar(&m) } } }
}
#[test] fn nombres() {
    let u = |t| url::Url::parse(t).unwrap(); let w = u("https://a.es/x/Informe%20a%C3%B1o.pdf?q=1");
    assert_eq!(nombre(None, None, &w, None), "Informe año.pdf");
    assert_eq!(nombre(Some("attachment; filename=\"a; b.zip\""), Some("no"), &w, None), "a; b.zip");
    assert_eq!(nombre(Some("attachment; filename=x.txt; filename*=UTF-8''%e2%82%ac.txt"), None, &w, None), "€.txt");
    assert_eq!(nombre(Some("attachment; filename=\"../../.bashrc\""), None, &w, None), "_.._.bashrc");
    assert_eq!(nombre(None, Some(".."), &u("blob:https://a.es/1"), Some("application/pdf")), "descarga.pdf");
    assert_eq!(nombre(Some("attachment"), None, &u("https://a.es/"), Some("text/csv; charset=x")), "descarga.csv");
    assert!(nombre(None, Some(&("ñ".repeat(300) + ".pdf")), &w, None).ends_with("ñ.pdf"));
}
#[cfg(test)] fn de(t: u64, marca: bool) -> Origen { Origen { url: "https://b.es/x?caduca".into(), primera: Some("https://a.es/x".into()), marca: marca.then(|| "\"m\"".into()), total: t } }
#[test] fn guardar() {
    let d = std::env::temp_dir().join(format!("bajar-{}", std::process::id())); let o = Origen::default; let mut b = Bajadas::nueva(d.clone(), None);
    assert_eq!(b.empieza(7, "a.txt", o()), Noticia::Empieza(1, d.join("a.txt"))); assert_eq!(b.trozo(7, b"hola"), Ok(None)); assert_eq!(b.acaba(7, Ok(())), Some(Noticia::Acaba(1, d.join("a.txt"))));
    assert_eq!(b.empieza(8, "a.txt", o()), Noticia::Empieza(2, d.join("a (1).txt"))); assert_eq!(b.quitar(2), Some(8)); assert_eq!(b.acaba(8, Ok(())), None);
    // Otro con el mismo nombre aparece mientras baja: se quedan los dos.
    assert_eq!(b.empieza(9, "b.txt", o()), Noticia::Empieza(3, d.join("b.txt"))); fs::write(d.join("b.txt"), "mio").unwrap(); assert_eq!(b.acaba(9, Ok(())), Some(Noticia::Acaba(3, d.join("b (1).txt")))); assert_eq!(fs::read(d.join("b.txt")).unwrap(), b"mio"); for f in ["b.txt", "b (1).txt"] { fs::remove_file(d.join(f)).unwrap() }
    // Lo que no se puede volver a pedir no se queda a medias.
    b.empieza(10, "c.txt", o()); assert_eq!(b.acaba(10, Err(Motivo::Corte)), Some(Noticia::Falla(4, Motivo::Corte)));
    assert_eq!(fs::read(d.join("a.txt")).unwrap(), b"hola"); assert_eq!(fs::read_dir(&d).unwrap().count(), 1); fs::remove_dir_all(d).unwrap();
}
#[test] fn seguir() {
    let d = std::env::temp_dir().join(format!("seguir-{}", std::process::id())); let p = d.join("papeles"); let mut b = Bajadas::nueva(d.clone(), Some(p.clone()));
    b.empieza(1, "a.iso", de(8, true)); let _ = b.trozo(1, b"hola"); assert!(b.sabe_seguir(1));
    // El motor dice que ha acabado, pero falta la mitad.
    assert_eq!(b.acaba(1, Ok(())), Some(Noticia::Para(1, Motivo::Corte, Some(1)))); assert!(b.tocan().1.is_some());
    assert_eq!(b.pedir(1, false), Some(Peticion { n: 1, url: "https://b.es/x?caduca".into(), desde: 4, marca: Some("\"m\"".into()) })); b.puesta(1, 2);
    // La dirección ha caducado: se vuelve a pasar por el enlace, una sola vez.
    assert_eq!(b.acaba(2, Err(Motivo::Estado(403))), Some(Noticia::Para(1, Motivo::Estado(403), Some(0)))); assert_eq!(b.tocan().0, [1]); assert_eq!(b.pedir(1, false).unwrap().url, "https://a.es/x"); b.puesta(1, 3);
    assert_eq!(b.acaba(3, Err(Motivo::Estado(403))), Some(Noticia::Para(1, Motivo::Estado(403), None))); assert!(b.pedir(1, true).is_some()); b.puesta(1, 4);
    assert_eq!(b.sigue(4, 4, de(8, true)), Some(Noticia::Va(1, 4))); let _ = b.trozo(4, b"mu"); assert_eq!(b.parar(1), Some((Some(4), Noticia::Para(1, Motivo::Pausa, None)))); assert_eq!(b.trozo(4, b"no"), Ok(None)); b.cerrar();
    // Otro día, con otro navegador. Mientras lo tiene uno, otro no lo coge.
    let mut b = Bajadas::nueva(d.clone(), Some(p.clone())); assert_eq!(b.recoger(), [(1, d.join("a.iso"), 6, 8, "pausa".into())]); assert!(Bajadas::<u8>::nueva(d.clone(), Some(p.clone())).recoger().is_empty());
    assert_eq!(b.pedir(1, true).unwrap().desde, 6); b.puesta(1, 5); assert_eq!(b.sigue(5, 6, de(8, true)), Some(Noticia::Va(1, 6))); let _ = b.trozo(5, b"nd"); assert!(b.total(1) == 8 && fs::read_dir(&p).unwrap().count() == 1);
    // El fichero ha cambiado y el servidor lo manda entero.
    b.parar(1); b.pedir(1, true); b.puesta(1, 6); assert_eq!(b.sigue(6, 0, de(3, true)), Some(Noticia::DeNuevo(1))); let _ = b.trozo(6, b"sol"); assert_eq!(b.acaba(6, Ok(())), Some(Noticia::Acaba(1, d.join("a.iso")))); assert_eq!(fs::read(d.join("a.iso")).unwrap(), b"sol"); assert_eq!(fs::read_dir(&p).unwrap().count(), 0);
    b.empieza(7, "b", Origen::default()); b.cerrar(); assert_eq!(fs::read_dir(&d).unwrap().count(), 2); fs::remove_dir_all(d).unwrap();
    assert_eq!([espera(&Motivo::Corte, 0, true), espera(&Motivo::Corte, 2, false), espera(&Motivo::Estado(429), 0, true), espera(&Motivo::Pausa, 0, true), espera(&Motivo::Corte, 9, true)], [Some(1), None, Some(15), None, None]);
}
