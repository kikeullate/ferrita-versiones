//! Los anuncios y los rastreadores que no se cargan: las listas públicas de EasyList y uBlock Origin, con el motor de filtros de Brave.
//! Se consulta desde los hilos de la red y de las páginas, sin pasar por el que dibuja.
use adblock::{Engine, lists::{FilterSet, ParseOptions}, request::Request, resources::Resource};
use servo::{ContentFilter, ContentFilterDecision as Que, HiddenElements, RequestDestination as Para, WebViewId};
use std::{collections::{BTreeMap, HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::{Arc, Condvar, Mutex, RwLock, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};
use url::Url;

/// En YouTube no se actúa de fábrica: cuando nota el bloqueo, deja de poner los vídeos.
const APARTE: [&str; 3] = ["youtube.com", "youtube-nocookie.com", "googlevideo.com"];
/// Con cada cambio en cómo se leen las listas, lo ya preparado deja de valer.
const TANDA: &str = "1";

struct Juego { motor: Engine, /** Lo que se esconde en cualquier web, en el orden de las listas. */ generales: Vec<String>, son: HashSet<String>, /** Las generales que hay que mirar siempre, porque no empiezan por una clase o un nombre. */ sueltas: usize, hoja: Arc<str>, /** Las hojas de las webs que apartan alguna general. */ otras: Mutex<Vec<(String, Arc<str>)>> }
#[derive(Default)] struct Cuenta { sitio: String, /** Las direcciones cortadas, para no contar dos veces la misma. */ vistas: HashSet<u64>, dicha: Option<(bool, usize)> }
pub struct Filtro { puesto: AtomicBool, juego: RwLock<Option<Arc<Juego>>>, /** Las webs que la persona ha puesto o quitado. */ webs: RwLock<BTreeMap<String, bool>>, ruta: PathBuf, cuentas: Mutex<HashMap<WebViewId, Cuenta>>, cargando: Mutex<bool>, listo: Condvar, }

fn sitio(h: &str) -> &str { h.strip_prefix("www.").unwrap_or(h) }
fn clase(d: Para) -> &'static str {
    match d { Para::Document => "document", Para::IFrame | Para::Frame => "subdocument", Para::Script | Para::Worker | Para::SharedWorker | Para::ServiceWorker | Para::AudioWorklet | Para::PaintWorklet => "script", Para::Style | Para::Xslt => "stylesheet", Para::Image => "image", Para::Font => "font", Para::Audio | Para::Video | Para::Track => "media", Para::Object | Para::Embed => "object", Para::None | Para::Json => "xmlhttprequest", Para::Report => "csp_report", _ => "other" }
}
/// Las listas llevan partes para cada navegador. De lo que nombran, aquí solo se cumple que es un navegador con las reglas de uBlock.
fn cumple(c: &str) -> bool { c.split("||").any(|o| o.split("&&").all(|t| { let t = t.trim(); match t.strip_prefix('!') { Some(t) => !matches!(t.trim(), "ext_ublock" | "cap_user_stylesheet"), None => matches!(t, "ext_ublock" | "cap_user_stylesheet") } })) }
/// Lo que vale de una lista: sin las partes de otros navegadores ni lo que mete programas en las webs, que no se admite.
fn limpia(t: &str) -> String {
    let mut s = String::with_capacity(t.len()); let mut pila: Vec<bool> = vec![];
    for l in t.lines() {
        if let Some(c) = l.strip_prefix("!#if ") { pila.push(cumple(c)); continue } if l.starts_with("!#else") { if let Some(x) = pila.last_mut() { *x = !*x } continue } if l.starts_with("!#endif") { pila.pop(); continue }
        if pila.contains(&false) || l.starts_with("! ") || l.contains("#+js(") || l.contains("#@#+js(") || l.contains("##^") || l.contains("#@#^") { continue }
        s.push_str(l); s.push('\n')
    }
    s
}
/// ¿Lo entiende la hoja de estilo? Las listas tienen condiciones propias, que no son de CSS.
fn es_css(s: &str) -> bool { !s.is_empty() && !s.contains(['{', '}']) && ![":has-text(", ":upward(", ":matches-", ":xpath(", ":style(", ":remove", ":min-text-length(", ":others(", ":watch-attr(", ":-abp-", ":matches(:", ":shadow("].iter().any(|x| s.contains(x)) }
/// Cada una en su regla: una que no se entienda no estropea las demás.
fn hoja<'a>(l: impl Iterator<Item = &'a String>) -> String { let mut t = String::new(); for s in l { t.push_str(s); t.push_str("{display:none!important}\n") } t }
fn generales(t: &str) -> Vec<String> {
    let fuera: HashSet<&str> = t.lines().filter_map(|l| l.strip_prefix("#@#").or_else(|| l.strip_prefix("*#@#"))).collect(); let mut ya = HashSet::new();
    t.lines().filter_map(|l| l.strip_prefix("##").or_else(|| l.strip_prefix("*##"))).filter(|s| es_css(s) && !fuera.contains(s) && ya.insert(*s)).map(String::from).collect()
}
impl Juego {
    fn nuevo(motor: Engine, generales: Vec<String>) -> Self {
        let son: HashSet<String> = generales.iter().cloned().collect(); let sueltas = motor.url_cosmetic_resources("https://ninguna.invalid/").hide_selectors.iter().filter(|s| son.contains(*s)).count();
        Self { motor, hoja: hoja(generales.iter()).into(), generales, son, sueltas, otras: Default::default() }
    }
    fn preparar(listas: &[String], recursos: Vec<Resource>) -> Self { let mut f = FilterSet::new(false); let mut g = String::new(); for l in listas { let l = limpia(l); g += &l; f.add_filter_list(l, ParseOptions::default()); } let mut m = Engine::new_with_filter_set(f); m.use_resources(recursos); Self::nuevo(m, generales(&g)) }
    fn esconder(&self, u: &Url) -> HiddenElements {
        let r = self.motor.url_cosmetic_resources(u.as_str()); let mut propias: Vec<&String> = r.hide_selectors.iter().filter(|s| !self.son.contains(*s) && es_css(s)).collect(); propias.sort();
        let own = (!propias.is_empty()).then(|| hoja(propias.into_iter())); if r.generichide { return HiddenElements { shared: None, own } }
        // Casi todas las webs comparten la misma hoja, ya preparada. Las que apartan alguna regla llevan la suya.
        let hay = r.hide_selectors.iter().filter(|s| self.son.contains(*s)).count(); if hay == self.sueltas && !r.exceptions.iter().any(|s| self.son.contains(s)) { return HiddenElements { shared: Some(self.hoja.clone()), own } }
        let h = u.host_str().unwrap_or("").to_string(); let mut o = self.otras.lock().unwrap(); if let Some(x) = o.iter().find(|x| x.0 == h) { return HiddenElements { shared: Some(x.1.clone()), own } }
        let todas = self.motor.url_cosmetic_resources("https://ninguna.invalid/").hide_selectors; let x: Arc<str> = hoja(self.generales.iter().filter(|s| !r.exceptions.contains(*s) && (!todas.contains(*s) || r.hide_selectors.contains(*s)))).into();
        if o.len() > 7 { o.remove(0); } o.push((h, x.clone())); HiddenElements { shared: Some(x), own }
    }
}
impl Filtro {
    pub fn nuevo(ruta: PathBuf) -> Arc<Self> { let f = Arc::new(Self { puesto: AtomicBool::new(true), juego: Default::default(), webs: Default::default(), ruta, cuentas: Default::default(), cargando: Mutex::new(true), listo: Condvar::new() }); f.leer(); f }
    fn leer(&self) { *self.webs.write().unwrap() = fs::read_to_string(&self.ruta).unwrap_or_default().lines().filter_map(|l| match l.split_once(' ')? { ("si", s) => Some((s.into(), true)), ("no", s) => Some((s.into(), false)), _ => None }).collect() }
    /// Lee las listas que haya, las más nuevas de cada una, y deja preparado lo que sale de ellas para la próxima vez.
    pub fn cargar(self: &Arc<Self>, casas: Vec<PathBuf>, cache: PathBuf, avisa: impl FnOnce() + Send + 'static) {
        *self.cargando.lock().unwrap() = true; let yo = self.clone();
        let _ = std::thread::Builder::new().name("filtro".into()).spawn(move || {
            let j = std::panic::catch_unwind(|| reunir(&casas, &cache)).ok().flatten(); if let Some(j) = j { *yo.juego.write().unwrap() = Some(Arc::new(j)) } else { eprintln!("motor-web: no hay listas de anuncios") }
            *yo.cargando.lock().unwrap() = false; yo.listo.notify_all(); avisa()
        });
    }
    /// Las listas. Lo primero que se pide puede llegar antes que ellas: se esperan un poco, que es cosa de milésimas.
    fn juego(&self) -> Option<Arc<Juego>> {
        if let Some(j) = &*self.juego.read().unwrap() { return Some(j.clone()) }
        let c = self.cargando.lock().unwrap(); if *c { drop(self.listo.wait_timeout_while(c, Duration::from_millis(600), |c| *c)) } else { drop(c) } self.juego.read().unwrap().clone()
    }
    /// Lo que se ha dicho de una web, o de aquella de la que cuelga.
    fn vale(&self, h: &str) -> bool { let w = self.webs.read().unwrap(); let mut h = sitio(h); loop { if let Some(x) = w.get(h) { return *x } if APARTE.contains(&h) { return false } match h.split_once('.') { Some((_, r)) if r.contains('.') => h = r, _ => return true } } }
    fn actua(&self, w: Option<WebViewId>, de: Option<&Url>) -> bool {
        self.puesto.load(Relaxed) && de.and_then(|u| u.host_str()).is_none_or(|h| self.vale(h)) && w.is_none_or(|w| self.cuentas.lock().unwrap().get(&w).is_none_or(|c| c.sitio.is_empty() || self.vale(&c.sitio)))
    }
    pub fn poner(&self, si: bool) { self.puesto.store(si, Relaxed); self.repasar() }
    pub fn repasar(&self) { for c in self.cuentas.lock().unwrap().values_mut() { c.dicha = None } }
    /// Cambia si se actúa en una web, y queda apuntado.
    pub fn cambiar(&self, u: &Url) {
        let Some(h) = u.host_str() else { return }; let h = sitio(h); self.leer(); let si = !self.vale(h); let mut w = self.webs.write().unwrap(); w.remove(h); drop(w); if self.vale(h) != si { self.webs.write().unwrap().insert(h.into(), si); }
        let t: String = self.webs.read().unwrap().iter().map(|(s, x)| format!("{} {s}\n", if *x { "si" } else { "no" })).collect(); if let Err(e) = fs::write(&self.ruta, t) { eprintln!("motor-web: {e}") } self.repasar()
    }
    /// La página que enseña una pestaña.
    pub fn pagina(&self, w: WebViewId, u: &Url) { let s = u.host_str().unwrap_or(""); let mut c = self.cuentas.lock().unwrap(); let c = c.entry(w).or_default(); if c.sitio != s { *c = Cuenta { sitio: s.into(), ..Default::default() } } }
    pub fn olvidar(&self, w: WebViewId) { self.cuentas.lock().unwrap().remove(&w); }
    /// Lo que ha cambiado desde la última vez: en qué pestaña, si se actúa en ella y cuánto se ha quitado.
    pub fn novedades(&self) -> Vec<(WebViewId, bool, usize)> {
        let p = self.puesto.load(Relaxed); self.cuentas.lock().unwrap().iter_mut().filter_map(|(w, c)| { let x = (p && self.vale(&c.sitio), c.vistas.len()); (c.dicha != Some(x)).then(|| { c.dicha = Some(x); (*w, x.0, x.1) }) }).collect()
    }
    fn mirar(&self, u: &Url, de: Option<&Url>, d: Para) -> Que {
        let (Some(j), Some(de)) = (self.juego(), de) else { return Que::Allow }; let Ok(p) = Request::new(u.as_str(), de.as_str(), clase(d), "get") else { return Que::Allow }; let r = j.motor.check_network_request(&p);
        if !r.should_block() { return Que::Allow } if let Some(x) = r.redirect { return Que::Replace(x) }
        // Un marco cortado dejaría a la página esperando a que acabe: se queda vacío.
        if matches!(d, Para::IFrame | Para::Frame) { Que::Replace("data:text/html,".into()) } else { Que::Block }
    }
}
pub struct Puesto(pub Arc<Filtro>);
impl ContentFilter for Puesto {
    fn check(&self, w: Option<WebViewId>, u: &Url, de: Option<&Url>, d: Para) -> Que {
        let f = &self.0;
        if d == Para::Document { if let Some(w) = w { let mut c = f.cuentas.lock().unwrap(); let c = c.entry(w).or_default(); *c = Cuenta { sitio: u.host_str().unwrap_or("").into(), ..Default::default() } } return Que::Allow }
        if !f.actua(w, de) { return Que::Allow } let q = f.mirar(u, de, d); if !matches!(q, Que::Allow) && let Some(w) = w && let Some(c) = f.cuentas.lock().unwrap().get_mut(&w) { use std::hash::{DefaultHasher, Hash, Hasher}; let mut h = DefaultHasher::new(); u.as_str().hash(&mut h); c.vistas.insert(h.finish()); } q
    }
    fn hides(&self, w: WebViewId, u: &Url, de: &Url, d: Para) -> bool { matches!(u.scheme(), "http" | "https") && self.0.actua(Some(w), Some(de)) && !matches!(self.0.mirar(u, Some(de), d), Que::Allow) }
    fn hidden_elements(&self, w: WebViewId, u: &Url) -> HiddenElements { if !self.0.actua(Some(w), Some(u)) { return Default::default() } self.0.juego().map(|j| j.esconder(u)).unwrap_or_default() }
}

/// Las listas, de la carpeta que tenga la más nueva de cada una. Si son las de la última vez, vale lo que se dejó preparado.
fn reunir(casas: &[PathBuf], cache: &Path) -> Option<Juego> {
    let mut l: BTreeMap<String, (std::time::SystemTime, u64, PathBuf)> = BTreeMap::new();
    for c in casas { for e in fs::read_dir(c).into_iter().flatten().flatten() { let n = e.file_name().to_string_lossy().into_owned(); if !n.ends_with(".txt") { continue } let Ok(m) = e.metadata() else { continue }; let x = (m.modified().ok()?, m.len(), e.path()); if l.get(&n).is_none_or(|o| o.0 < x.0) { l.insert(n, x); } } }
    if l.is_empty() { return None }
    let recursos: Vec<Resource> = casas.iter().find_map(|c| serde_json::from_slice(&fs::read(c.join("recursos.json")).ok()?).ok()).unwrap_or_default();
    let seña = format!("{TANDA} {} {}", env!("CARGO_PKG_VERSION"), l.iter().map(|(n, x)| format!("{n}:{}:{}", x.1, x.0.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()))).collect::<Vec<_>>().join(" "));
    if fs::read_to_string(cache.join("seña")).is_ok_and(|s| s == seña) && let (Ok(b), Ok(g)) = (fs::read(cache.join("motor")), fs::read_to_string(cache.join("generales"))) { let mut m = Engine::default(); if m.deserialize(&b).is_ok() { m.use_resources(recursos); return Some(Juego::nuevo(m, g.lines().map(String::from).collect())) } }
    let t: Vec<String> = l.values().filter_map(|x| fs::read(&x.2).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).collect(); let j = Juego::preparar(&t, recursos);
    // La seña, al final: si se corta a medias, lo que haya no cuenta.
    let _ = fs::create_dir_all(cache); let _ = fs::remove_file(cache.join("seña")); let n = format!(".{}", std::process::id());
    let pon = |x: &str, b: &[u8]| { let p = cache.join(format!("{x}{n}")); fs::write(&p, b).and_then(|()| fs::rename(&p, cache.join(x))) }; if let Err(e) = pon("motor", &j.motor.serialize()).and_then(|()| pon("generales", j.generales.join("\n").as_bytes())).and_then(|()| pon("seña", seña.as_bytes())) { eprintln!("motor-web: {e}") }
    Some(j)
}
#[cfg(test)] mod pruebas {
    use super::*;
    fn u(x: &str) -> Url { Url::parse(x).unwrap() }
    #[test] fn partes_de_otros_navegadores() { assert_eq!(limpia("! nota\na\n!#if env_firefox\nb\n!#else\nc\n!#if ext_ublock\nd\n!#endif\n!#endif\ne.com##+js(x)\n##.f"), "a\nc\nd\n##.f\n"); assert!(cumple("!env_mobile") && cumple("env_mobile || ext_ublock") && !cumple("ext_ublock && cap_html_filtering")) }
    #[test] fn corta_y_esconde() {
        let j = Juego::preparar(&["||mala.com^$third-party\n||mala.com/bien.js\n@@||mala.com/bien.js\n##.anuncio\n##.otro\n##a[href*=\"zz\"]\n##.p:has-text(x)\nuna.es##.suyo\ndos.es#@#.otro\n@@||tres.es^$generichide".into()], vec![]);
        let m = |x: &str, de: &str| j.motor.check_network_request(&Request::new(x, de, "script", "get").unwrap()).should_block(); assert!(m("https://a.mala.com/x.js", "https://una.es")); assert!(!m("https://mala.com/x.js", "https://mala.com")); assert!(!m("https://mala.com/bien.js", "https://una.es"));
        assert_eq!(j.generales, [".anuncio", ".otro", "a[href*=\"zz\"]"]); let a = j.esconder(&u("https://una.es/")); assert!(Arc::ptr_eq(a.shared.as_ref().unwrap(), &j.hoja)); assert_eq!(a.own.unwrap(), ".suyo{display:none!important}\n");
        let b = j.esconder(&u("https://dos.es/")).shared.unwrap(); assert!(b.contains(".anuncio{") && !b.contains(".otro{") && b.contains("a[href")); assert!(j.esconder(&u("https://tres.es/")).shared.is_none());
    }
    #[test] fn por_web() {
        let r = std::env::temp_dir().join(format!("filtro-{}", std::process::id())); let f = Filtro::nuevo(r.clone()); assert!(f.vale("www.elpais.com") && !f.vale("m.youtube.com"));
        f.cambiar(&u("https://www.elpais.com/x")); assert!(!f.vale("elpais.com") && !f.vale("cinco.elpais.com") && f.vale("otro.com")); f.cambiar(&u("https://www.youtube.com")); assert!(f.vale("m.youtube.com")); assert_eq!(fs::read_to_string(&r).unwrap(), "no elpais.com\nsi youtube.com\n");
        f.cambiar(&u("https://elpais.com")); f.cambiar(&u("https://youtube.com")); assert_eq!(fs::read_to_string(&r).unwrap(), ""); let _ = fs::remove_file(r);
    }
}
#[test] #[ignore] fn con_las_de_verdad() { use std::time::Instant;
    let t = Instant::now(); let d = PathBuf::from(std::env::var("LISTAS").unwrap()); let c = std::env::temp_dir().join("filtro-cache"); let j = reunir(&[d.clone()], &c).unwrap(); eprintln!("preparar {:?}", t.elapsed()); let t = Instant::now(); let k = reunir(&[d.clone()], &c).unwrap(); eprintln!("leer {:?}, generales {}, sueltas {}", t.elapsed(), k.generales.len(), k.sueltas);
    eprintln!("{:?}", serde_json::from_slice::<Vec<Resource>>(&fs::read(d.join("recursos.json")).unwrap()).map(|x| x.len()).map_err(|e| e.to_string()));
    for x in ["https://www.google-analytics.com/analytics.js", "https://www.googletagmanager.com/gtm.js?id=GTM-X", "https://elpais.com/estilo.js"] { let t = Instant::now(); let r = j.motor.check_network_request(&Request::new(x, "https://elpais.com", "script", "get").unwrap()); eprintln!("{x} {} {:?} {:?}", r.should_block(), r.redirect.map(|x| x.len()), t.elapsed()) }
    let t = Instant::now(); let e = k.esconder(&Url::parse("https://elpais.com/").unwrap()); eprintln!("esconder {:?} {} {:?}", t.elapsed(), e.shared.unwrap().len(), e.own);
}
