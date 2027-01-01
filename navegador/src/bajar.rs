//! Las descargas: Servo entrega el fichero a trozos y aquí se guarda en la carpeta Descargas.
use std::{collections::HashMap, fs, io::Write, path::{Path, PathBuf}, time::Instant};

struct Bajada<I> { n: u64, id: I, f: Option<fs::File>, parte: PathBuf, ruta: PathBuf, bajado: u64, visto: Instant }
pub struct Bajadas<I> { carpeta: PathBuf, v: HashMap<u64, Bajada<I>>, n: u64 }
/// Lo que hay que contarle a la ventana.
#[derive(Debug, PartialEq)] pub enum Noticia { Empieza(u64, PathBuf), Va(u64, u64), Acaba(u64, PathBuf), Falla(u64, String) }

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
impl<I: PartialEq + Copy> Bajadas<I> {
    pub fn nueva(carpeta: PathBuf) -> Self { Self { carpeta, v: HashMap::new(), n: 0 } }
    pub fn empieza(&mut self, id: I, nombre: &str) -> Noticia {
        self.n += 1; let n = self.n; let _ = fs::create_dir_all(&self.carpeta);
        for i in 0..10000 {
            let ruta = numerado(&self.carpeta.join(nombre), i); if ruta.symlink_metadata().is_ok() { continue }
            let parte = PathBuf::from(format!("{}.parte", ruta.display()));
            match fs::File::options().write(true).create_new(true).open(&parte) {
                Ok(f) => { self.v.insert(n, Bajada { n, id, f: Some(f), parte, ruta: ruta.clone(), bajado: 0, visto: Instant::now() }); return Noticia::Empieza(n, ruta) }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Noticia::Falla(n, e.to_string()),
            }
        }
        Noticia::Falla(n, "demasiados ficheros con el mismo nombre".into())
    }
    fn cual(&mut self, id: I) -> Option<&mut Bajada<I>> { self.v.values_mut().find(|b| b.id == id) }
    /// Guarda un trozo. Da `Err` con la noticia si no se ha podido, para que se corte la descarga.
    pub fn trozo(&mut self, id: I, d: &[u8]) -> Result<Option<Noticia>, Noticia> {
        let Some(b) = self.cual(id) else { return Ok(None) };
        if let Some(f) = &mut b.f && let Err(e) = f.write_all(d) { let n = b.n; self.quitar(n); return Err(Noticia::Falla(n, e.to_string())) }
        b.bajado += d.len() as u64; if b.visto.elapsed().as_millis() < 200 { return Ok(None) }
        b.visto = Instant::now(); Ok(Some(Noticia::Va(b.n, b.bajado)))
    }
    pub fn acaba(&mut self, id: I, bien: bool) -> Option<Noticia> {
        let n = self.cual(id)?.n; if !bien { self.quitar(n); return Some(Noticia::Falla(n, String::new())) }
        let mut b = self.v.remove(&n)?; let r = b.f.take().map_or(Ok(()), |f| f.sync_all());
        // Mientras bajaba puede haber aparecido otro con ese nombre: no se pisa.
        b.ruta = (0..10000).map(|i| numerado(&b.ruta, i)).find(|r| r.symlink_metadata().is_err()).unwrap_or(b.ruta);
        Some(match r.and_then(|()| fs::rename(&b.parte, &b.ruta)) { Ok(()) => Noticia::Acaba(n, b.ruta), Err(e) => { let _ = fs::remove_file(&b.parte); Noticia::Falla(n, e.to_string()) } })
    }
    /// Deja una descarga a medias y borra lo que llevara. Devuelve su identificador, para avisar al motor.
    pub fn quitar(&mut self, n: u64) -> Option<I> { let b = self.v.remove(&n)?; let _ = fs::remove_file(&b.parte); Some(b.id) }
    pub fn quitar_todas(&mut self) { for n in self.v.keys().copied().collect::<Vec<_>>() { self.quitar(n); } }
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
#[test] fn guardar() {
    let d = std::env::temp_dir().join(format!("bajar-{}", std::process::id())); let mut b = Bajadas::nueva(d.clone());
    assert_eq!(b.empieza(7, "a.txt"), Noticia::Empieza(1, d.join("a.txt"))); assert_eq!(b.trozo(7, b"hola"), Ok(None)); assert_eq!(b.acaba(7, true), Some(Noticia::Acaba(1, d.join("a.txt"))));
    assert_eq!(b.empieza(8, "a.txt"), Noticia::Empieza(2, d.join("a (1).txt"))); assert_eq!(b.quitar(2), Some(8)); assert_eq!(b.acaba(8, true), None);
    // Otro con el mismo nombre aparece mientras baja: se quedan los dos.
    assert_eq!(b.empieza(9, "b.txt"), Noticia::Empieza(3, d.join("b.txt"))); fs::write(d.join("b.txt"), "mio").unwrap(); assert_eq!(b.acaba(9, true), Some(Noticia::Acaba(3, d.join("b (1).txt")))); assert_eq!(fs::read(d.join("b.txt")).unwrap(), b"mio"); for f in ["b.txt", "b (1).txt"] { fs::remove_file(d.join(f)).unwrap() }
    assert_eq!(fs::read(d.join("a.txt")).unwrap(), b"hola"); assert_eq!(fs::read_dir(&d).unwrap().count(), 1); fs::remove_dir_all(d).unwrap();
}
