//! El motor web de Ferrita: Servo sin ventana. Dibuja las páginas en memoria compartida y habla por la entrada y la salida
//! estándar con el programa `navegador`, que pone la ventana, las pestañas y los menús.
//!
//! Va en un proceso aparte por dos motivos: necesita la biblioteca de C del sistema (lleva SpiderMonkey y GStreamer), y si
//! una página lo tumba, la ventana sigue ahí y lo vuelve a arrancar.
mod atasco;
mod caida;
mod cauce;
mod directo;
mod filtro;
mod latido;
mod bajar;
mod linea;
mod pantalla;
mod traduce;
use atasco::Atasco;
use bajar::{Bajadas, Motivo, Noticia};
use directo::Directo;
use linea::{partir, unir};
use memmap2::MmapMut;
use servo::{*, CSSPixel, DeviceIndependentPixel, DevicePixel};
use std::{cell::{Cell, RefCell}, collections::{BTreeMap, BTreeSet}, fs, io::{BufRead, Write}, panic::{catch_unwind, AssertUnwindSafe}, path::PathBuf, rc::Rc, str::FromStr, sync::mpsc::{channel, Sender}, time::{Duration, Instant}};
use dpi::PhysicalSize;
use euclid::{Point2D, Scale};
use url::Url;

enum Suceso { Despierta, Orden(Vec<String>), Fin }
#[derive(Clone)] struct Despertador(Sender<Suceso>);
impl EventLoopWaker for Despertador { fn clone_box(&self) -> Box<dyn EventLoopWaker> { Box::new(self.clone()) } fn wake(&self) { let _ = self.0.send(Suceso::Despierta); } }

fn di(c: &[&str]) { let mut s = std::io::stdout().lock(); let _ = s.write_all(unir(c).as_bytes()).and_then(|()| s.flush()); }
macro_rules! di { ($($x:expr),* $(,)?) => { di(&[$(&$x.to_string()),*]) } }

/// Memoria compartida con la ventana: dos fotogramas, para que uno se dibuje mientras el otro se mira.
struct Lienzo { ruta: PathBuf, mapa: MmapMut, w: u32, h: u32, ocupado: [bool; 2] }
impl Lienzo {
    fn nuevo(ruta: PathBuf, w: u32, h: u32) -> std::io::Result<Self> {
        let _ = fs::remove_file(&ruta);
        use std::os::unix::fs::OpenOptionsExt;
        let f = fs::File::options().read(true).write(true).create_new(true).mode(0o600).open(&ruta)?; f.set_len(w as u64 * h as u64 * 8)?;
        Ok(Self { mapa: unsafe { MmapMut::map_mut(&f)? }, ruta, w, h, ocupado: [false; 2] })
    }
}
impl Drop for Lienzo { fn drop(&mut self) { let _ = fs::remove_file(&self.ruta); } }

struct Pestana { w: WebView, sucia: Cell<bool> }
/// Algo que la página ha pedido y que espera la respuesta de la ventana.
enum Pregunta { Lista(SelectElement), Color(ColorPicker), Fecha(DateTimePicker), Fichero(FilePicker), Dialogo(SimpleDialog), Menu(ContextMenu), Permiso(PermissionRequest), Clave(AuthenticationRequest), Salir(AllowOrDenyRequest), Pegar(StringRequest), Pantalla(DisplayMediaRequest) }
struct Motor { servo: RefCell<Option<Servo>>, gl: Rc<dyn RenderingContext>, p: RefCell<BTreeMap<u64, Pestana>>, activa: Cell<u64>, lienzo: RefCell<Option<Lienzo>>, preguntas: RefCell<BTreeMap<u64, Pregunta>>, n: Cell<u64>, pista: Cell<Option<EmbedderControlId>>, carpeta: PathBuf, limpia: Cell<bool>, tam: Cell<(u32, u32, f32)>, /** Las pestañas que se están traduciendo. */ traduce: RefCell<Traduce>, /** Lo que mide la pantalla, y la ventana entera. */ pantalla: Cell<Option<(DeviceIntSize, DeviceIntSize)>>, tema: Cell<Option<Theme>>, bajadas: RefCell<Bajadas<DownloadId>>, avisa: Sender<Suceso>, /** Cuándo despertará el próximo reintento de una descarga. */ despierta: Cell<Option<Instant>>, claras: RefCell<Claras>, filtro: std::sync::Arc<filtro::Filtro>, datos: PathBuf, yo: RefCell<std::rc::Weak<Motor>>, /** El camino corto a la pantalla, si la ventana lo admite. */ directo: RefCell<Option<Directo>>, cauce: Option<i32>, atasco: std::sync::Arc<Atasco> }

/// Las webs que la persona quiere ver en claro aunque el tema sea oscuro. Una por línea, en la carpeta del motor.
struct Claras { ruta: PathBuf, l: BTreeSet<String> }
impl Claras {
    fn leer(ruta: PathBuf) -> Self { Self { l: fs::read_to_string(&ruta).unwrap_or_default().lines().map(String::from).collect(), ruta } }
    fn sitio(u: &Url) -> String { u.host_str().map_or_else(|| u.scheme().into(), |h| h.strip_prefix("www.").unwrap_or(h).into()) }
    fn esta(&self, u: &Url) -> bool { self.l.contains(&Self::sitio(u)) }
    fn cambiar(&mut self, u: &Url) { *self = Self::leer(std::mem::take(&mut self.ruta)); let s = Self::sitio(u); if !self.l.remove(&s) { self.l.insert(s); } let t: String = self.l.iter().map(|s| format!("{s}\n")).collect(); if let Err(e) = fs::write(&self.ruta, t) { eprintln!("motor-web: {e}") } }
}

fn caja(r: servo::DeviceIntRect) -> [String; 4] { [r.min.x.to_string(), r.min.y.to_string(), r.width().to_string(), r.height().to_string()] }
fn si(x: bool) -> &'static str { if x { "1" } else { "0" } }

impl Motor {
    fn cual(&self, w: &WebView) -> u64 { self.p.borrow().iter().find(|(_, p)| p.w == *w).map_or(0, |(i, _)| *i) }
    fn web(&self, id: u64) -> Option<WebView> { self.p.borrow().get(&id).map(|p| p.w.clone()) }
    fn numero(&self) -> u64 { self.n.set(self.n.get() + 1); self.n.get() }
    fn preguntar(&self, p: Pregunta) -> u64 { let n = self.numero(); self.preguntas.borrow_mut().insert(n, p); n }
    fn delegado(&self) -> Rc<Motor> { self.yo.borrow().upgrade().unwrap() }
    fn poner(&self, id: u64, w: WebView, u: Option<&Url>) {
        let (_, _, e) = self.tam.get(); w.set_hidpi_scale_factor(Scale::new(e)); 
        self.entonar(&w, u); self.p.borrow_mut().insert(id, Pestana { w, sucia: Cell::new(true) });
    }
    /// Le dice a una pestaña si toca verla en oscuro: manda el tema, salvo en las webs que se han pedido en claro.
    fn entonar(&self, w: &WebView, u: Option<&Url>) -> bool { let clara = u.is_some_and(|u| self.claras.borrow().esta(u)); if let Some(t) = self.tema.get() { w.notify_theme_change(if clara { Theme::Light } else { t }) } clara }
    fn ver(&self, id: u64) {
        // Con una pestaña que no existe (la 0), se esconden todas: así una página que no se ve apenas gasta.
        for (i, p) in self.p.borrow().iter() { if *i != id { p.w.set_focused(false); p.w.hide() } }
        self.activa.set(id); let Some(w) = self.web(id) else { return };
        let (a, b, e) = self.tam.get();
        w.set_hidpi_scale_factor(Scale::new(e)); w.resize(PhysicalSize::new(a, b)); w.show(); w.set_focused(true);
        if let Some(p) = self.p.borrow().get(&id) { p.sucia.set(true) }
    }
    fn ensuciar(&self) { if let Some(p) = self.p.borrow().get(&self.activa.get()) { p.sucia.set(true) } }
    /// Dibuja la pestaña que se está viendo, si ha cambiado y la ventana ya ha recogido alguno de los dos fotogramas.
    fn dibujar(&self) {
        let id = self.activa.get(); let Some(w) = self.p.borrow().get(&id).filter(|p| p.sucia.get()).map(|p| p.w.clone()) else { return };
        let t = self.gl.size(); let corto = self.dibujar_directo(id, &w, t.width, t.height); if corto.is_some() { return }
        let mut l = self.lienzo.borrow_mut();
        if l.as_ref().is_none_or(|l| (l.w, l.h) != (t.width, t.height)) {
            let ruta = self.carpeta.join(format!("ferrita-web-{}-{}", std::process::id(), self.numero()));
            *l = match Lienzo::nuevo(ruta, t.width, t.height) { Ok(l) => Some(l), Err(e) => { eprintln!("motor-web: {e}"); return } };
            let l = l.as_ref().unwrap(); di!("lienzo", l.ruta.display(), l.w, l.h);
        }
        let l = l.as_mut().unwrap(); let Some(k) = l.ocupado.iter().position(|o| !o) else { return };
        if let Some(p) = self.p.borrow().get(&id) { p.sucia.set(false) }
        w.paint();
        let n = l.w as usize * l.h as usize * 4; let gl = self.gl.gleam_gl_api();
        self.gl.prepare_for_rendering();
        // Al revés de como lo quiere la pantalla: la fila de abajo va primero. Le da la vuelta la ventana al copiarlo.
        gl.read_pixels_into_buffer(0, 0, l.w as i32, l.h as i32, 0x80E1 /* BGRA */, 0x1401 /* UNSIGNED_BYTE */, &mut l.mapa[k * n..(k + 1) * n]);
        self.gl.present(); l.ocupado[k] = true; di!("foto", id, k);
    }
    /// Por el camino corto: la página se queda en la tarjeta gráfica. Si no se puede, no devuelve nada y se sigue por el de siempre.
    fn dibujar_directo(&self, id: u64, w: &WebView, an: u32, al: u32) -> Option<()> {
        let mut c = self.directo.borrow_mut(); let d = c.as_mut()?; let _ = self.gl.make_current();
        match d.medir(an, al) {
            Ok(None) => {} Ok(Some(p)) => { if !directo::mandar(self.cauce?, &p.fds) { eprintln!("motor-web: la ventana no recoge las hojas"); *c = None; return None } di(&p.linea.iter().map(String::as_str).collect::<Vec<_>>()); *self.lienzo.borrow_mut() = None }
            Err(e) => { self.atasco.nota("páginas", format!("se copian: {e}")); *c = None; return None }
        }
        let Some(k) = d.libre() else { return Some(()) };
        if let Some(p) = self.p.borrow().get(&id) { p.sucia.set(false) }
        w.paint(); self.gl.prepare_for_rendering(); let bien = d.estampar(k); self.gl.present();
        if !bien { self.atasco.nota("páginas", "se copian: la tarjeta no las duplica bien".into()); *c = None; self.ensuciar(); return None } di!("cuadro", id, d.vez, k); Some(())
    }
    fn orden(&self, o: &[String]) -> bool {
        let t = |i: usize| o.get(i).map_or("", String::as_str); let n = |i: usize| t(i).parse::<f64>().unwrap_or(0.); let id = t(1).parse::<u64>().unwrap_or(0);
        let punto = |i: usize| WebViewPoint::from(Point2D::<f32, DevicePixel>::new(n(i) as f32, n(i + 1) as f32));
        match t(0) {
            "abrir" => {
                let u = Url::parse(t(2)).unwrap_or_else(|_| Url::parse("about:blank").unwrap());
                let w = { let s = self.servo.borrow(); WebViewBuilder::new(s.as_ref().unwrap(), self.gl.clone()).delegate(self.delegado()).clipboard_delegate(self.delegado()).hidpi_scale_factor(Scale::new(self.tam.get().2)).url(u.clone()).build() };
                self.atasco.empieza(id, &u); w.hide(); self.poner(id, w, Some(&u));
            }
            "ver" => self.ver(id),
            // La persona ha dejado abrir la ventana que la página quería: la abre la propia página, para que puedan hablarse (así se entra con la cuenta de otra web).
            "deja" => if let Some(w) = self.web(id) { w.notify_user_activation(); w.evaluate_javascript(format!("void open({:?})", t(2)), |_| {}) },
            "tam" => { let (w, h) = ((n(1) as u32).clamp(1, 16384), (n(2) as u32).clamp(1, 16384)); let e = (n(3) as f32).clamp(0.5, 8.); self.tam.set((w, h, e)); if let Some(p) = self.web(self.activa.get()) { p.set_hidpi_scale_factor(Scale::new(e)); p.resize(PhysicalSize::new(w, h)); if let Some(p) = self.p.borrow().get(&self.activa.get()) { p.sucia.set(true) } } else { self.gl.resize(PhysicalSize::new(w, h)) } }
            "pantalla" => { let t = |i: usize| DeviceIntSize::new((n(i) as i32).clamp(1, 32768), (n(i + 1) as i32).clamp(1, 32768)); self.pantalla.set(Some((t(1), t(3)))) }
            "zoom" => if let Some(w) = self.web(id) { w.set_page_zoom((n(2) as f32).clamp(0.2, 5.)) },
            "tema" => { let x = if t(1) == "claro" { Theme::Light } else { Theme::Dark }; self.tema.set(Some(x)); fondo(x); for p in self.p.borrow().values() { self.entonar(&p.w, p.w.url().as_ref()); } }
            "claridad" => if let Some(u) = self.web(id).and_then(|w| w.url()) { self.claras.borrow_mut().cambiar(&u); for (i, p) in self.p.borrow().iter() { let c = self.entonar(&p.w, p.w.url().as_ref()); di!("clara", i, si(c)) } }
            "filtro" => match t(1) { "web" => if let Some(u) = self.web(n(2) as u64).and_then(|w| w.url()) { self.filtro.cambiar(&u) }, "nuevas" => cargar(&self.filtro, None), x => self.filtro.poner(x == "1") },
            "visto" => if let Some(l) = &mut *self.lienzo.borrow_mut() && t(1) == l.ruta.to_string_lossy() && let Some(x) = l.ocupado.get_mut(n(2) as usize) { *x = false },
            "directo" if self.cauce.is_some() && self.directo.borrow().is_none() => {
                let v: Vec<u64> = o[1..].iter().filter_map(|x| x.parse().ok()).collect(); let _ = self.gl.make_current();
                match Directo::nuevo(self.gl.gleam_gl_api(), &v) { Ok(d) => { self.atasco.nota("páginas", format!("a la pantalla sin copiarse ({})", d.como())); *self.directo.borrow_mut() = Some(d) } Err(e) => self.atasco.nota("páginas", format!("se copian: {e}")) } self.ensuciar()
            }
            "libre" => if let Some(d) = &mut *self.directo.borrow_mut() { d.soltar(id, n(2) as usize) },
            "copia" => { self.atasco.nota("páginas", "se copian: el escritorio no admite las imágenes de esta tarjeta".into()); *self.directo.borrow_mut() = None; self.ensuciar() }
            "repinta" => {
                // Si no queda dónde pintar, es que se ha perdido la cuenta de lo que la ventana tenía: se empieza de nuevo.
                if let Some(d) = &mut *self.directo.borrow_mut() && d.libre().is_none() { d.renovar() } { let mut l = self.lienzo.borrow_mut(); if l.as_ref().is_some_and(|l| l.ocupado.iter().all(|o| *o)) { *l = None } }
                if t(1) == "ciega" { self.atasco.nota("imagen", "la pestaña no enseñaba nada y se ha pedido otra vez".into()) } self.ensuciar()
            }
            "traducir" => { let par: Vec<PathBuf> = o[3..].iter().map(PathBuf::from).collect(); if !par.is_empty() { self.traduce.borrow_mut().p.insert(id, EnOtroIdioma { de: t(2).into(), par }); self.traduce_mira() } }
            "original" => { self.traduce.borrow_mut().p.remove(&id); if let Some(w) = self.web(id) { w.evaluate_javascript(format!("void window[{0:?}]?.quita()", self.llave()), |_| {}) } di!("traduce", id, 0) }
            "traduce-mira" => { self.traduce.borrow_mut().late = false; self.traduce_mira() }
            "traduce-tanda" => if id == self.activa.get() { self.tanda(id, t(2).into()) }, "traduce-otra" => self.otra_pagina(id), "traduce-idioma" => self.traduce_idioma(id, t(2)),
            "traducido" => self.traducido(o.get(1).map(String::as_str)),
            "idioma-mira" => self.mirar_idioma(id),
            "cerrar" => { self.traduce.borrow_mut().p.remove(&id); self.atasco.acaba(id, false); let p = self.p.borrow_mut().remove(&id); if let Some(p) = &p { self.filtro.olvidar(p.w.id()) } drop(p) }
            "responde" => { let p = self.preguntas.borrow_mut().remove(&id); if let Some(p) = p { self.responder(p, &o[2..]) } }
            "pausar" => { let r = self.bajadas.borrow_mut().parar(id); if let Some((i, n)) = r { if let (Some(i), Some(s)) = (i, &*self.servo.borrow()) { s.cancel_download(i) } contar(&self.bajadas.borrow(), n) } }
            "seguir" => self.seguir(id, true),
            "nobajar" => { let i = self.bajadas.borrow_mut().quitar(id); if let (Some(i), Some(s)) = (i, &*self.servo.borrow()) { s.cancel_download(i) } }
            // Las webs guardan cosas en muchos sitios (cookies, `localStorage`, IndexedDB, cachés) y las páginas abiertas siguen con ellas en la memoria:
            // lo único que lo borra todo de verdad es cerrarse, vaciar la carpeta y que la ventana vuelva a abrir las páginas.
            "borrar" => { self.limpia.set(true); return false }
            "fin" => return false,
            // Solo para las pruebas: un fallo a propósito.
            "falla" if std::env::var_os("FERRITA_WEB_CONSOLA").is_some() => panic!("a propósito"),
            _ => if let Some(w) = self.web(id) { match t(0) {
                "ir" => if let Ok(u) = Url::parse(t(2)) { self.entonar(&w, Some(&u)); self.atasco.empieza(id, &u); w.load(u) },
                "atras" => { if w.can_go_back() { w.go_back(1); } } "adelante" => { if w.can_go_forward() { w.go_forward(1); } }
                "recargar" => { if let Some(u) = w.url() { self.atasco.empieza(id, &u) } w.reload() } "ventana" => w.exit_fullscreen(),
                "parar" => { self.atasco.acaba(id, false); w.stop_loading(); di!("carga", id, 3) }
                "raton" => { w.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(punto(2)))); }
                "fuera" => { w.notify_input_event(InputEvent::MouseLeftViewport(MouseLeftViewportEvent::default())); }
                "boton" => {
                    let b = match t(3) { "1" => MouseButton::Primary, "2" => MouseButton::Secondary, "3" => MouseButton::Auxiliary, "4" => MouseButton::Back, "5" => MouseButton::Forward, _ => return true };
                    w.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(if t(2) == "1" { MouseButtonAction::Down } else { MouseButtonAction::Up }, b, punto(4))));
                }
                "rueda" => { w.notify_input_event(InputEvent::Wheel(WheelEvent::new(WheelDelta { x: n(2), y: n(3), z: 0., mode: WheelMode::DeltaPixel }, punto(4), modos(n(6) as u32)).with_source(match t(7) { "muesca" => WheelSource::Notch, "dedos" => WheelSource::Fingers, "fin" => WheelSource::FingersLifted, _ => WheelSource::Exact }))); }
                "tecla" => {
                    // Al soltar Control, la página ya no debe creer que sigue pulsada, y al revés.
                    let mut q = modos(n(5) as u32); q.set(match t(3) { "Control" => Modifiers::CONTROL, "Shift" => Modifiers::SHIFT, "Alt" => Modifiers::ALT, "Meta" => Modifiers::META, _ => Modifiers::empty() }, t(2) == "1");
                    let k = KeyboardEvent::new_without_event(if t(2) == "1" { KeyState::Down } else { KeyState::Up }, Key::from_str(t(3)).unwrap_or_else(|_| Key::Character(t(3).into())), Code::from_str(t(4)).unwrap_or(Code::Unidentified), if t(4).starts_with("Numpad") { Location::Numpad } else if t(4).ends_with("Right") && t(3) != "ArrowRight" { Location::Right } else if t(4).ends_with("Left") && t(3) != "ArrowLeft" { Location::Left } else { Location::Standard }, q, t(6) == "1", false);
                    w.notify_input_event(InputEvent::Keyboard(k));
                }
                "editar" => { w.notify_input_event(InputEvent::EditingAction(match t(2) { "copiar" => ClipboardAction::Copy, "cortar" => ClipboardAction::Cut, _ => ClipboardAction::Paste })); }
                "medio" => w.notify_media_session_action_event(if t(2) == "seguir" { MediaSessionActionType::Play } else { MediaSessionActionType::Pause }),
                "calla" => w.set_muted(t(2) == "1"),
                "guion" => { let i = t(3).to_string(); w.evaluate_javascript(t(2), move |r| di!("dicho", i, match r { Ok(JSValue::String(t)) => t, Ok(v) => format!("{v:?}"), Err(e) => format!("error: {e:?}") })) }
                _ => eprintln!("motor-web: no entiendo «{}»", t(0)),
            } }
        }
        true
    }
    /// `r`: lo que ha elegido la persona; vacío si lo ha dejado sin contestar.
    fn responder(&self, p: Pregunta, r: &[String]) {
        let uno = r.first().map(String::as_str);
        match p {
            Pregunta::Lista(mut s) => { if uno.is_some() { s.select(r.iter().filter_map(|x| x.parse().ok()).collect()) } s.submit() }
            Pregunta::Color(mut c) => { if let Some(v) = uno.and_then(|x| u32::from_str_radix(x, 16).ok()) { c.select(Some(RgbColor { red: (v >> 16) as u8, green: (v >> 8) as u8, blue: v as u8 })) } c.submit() }
            Pregunta::Fecha(f) => if let Some(v) = uno { f.submit(v.into()) },
            Pregunta::Fichero(mut f) => if uno.is_some() { f.select(&r.iter().map(PathBuf::from).collect::<Vec<_>>()); f.submit() } else { f.dismiss() },
            Pregunta::Dialogo(d) => match (d, uno) { (SimpleDialog::Prompt(mut p), Some(t)) => { p.set_current_value(t); p.confirm() } (d, Some(_)) => d.confirm(), (d, None) => d.dismiss() },
            Pregunta::Menu(m) => match uno.and_then(accion) { Some(a) => m.select(a), None => m.dismiss() },
            Pregunta::Permiso(p) => if uno == Some("1") { p.allow() } else { p.deny() },
            Pregunta::Salir(p) => if uno == Some("1") { p.allow() } else { p.deny() },
            Pregunta::Clave(a) => if let [u, c] = r { a.authenticate(u.clone(), c.clone()) },
            Pregunta::Pantalla(p) => if let [q, w, h] = r { let v = q.starts_with("ventana"); p.share(DisplaySource { id: q.clone(), label: if v { "Ventana" } else { "Pantalla" }.into(), surface: if v { DisplaySurface::Window } else { DisplaySurface::Monitor }, width: w.parse().unwrap_or(1), height: h.parse().unwrap_or(1) }) },
            Pregunta::Pegar(p) => match uno { Some(t) => p.success(t.into()), None => p.failure("no hay texto".into()) },
        }
    }
}
fn modos(m: u32) -> Modifiers { let mut o = Modifiers::empty(); o.set(Modifiers::CONTROL, m & 1 != 0); o.set(Modifiers::SHIFT, m & 2 != 0); o.set(Modifiers::ALT, m & 4 != 0); o.set(Modifiers::META, m & 8 != 0); o }
const ACCIONES: [(ContextMenuAction, &str); 11] = [(ContextMenuAction::GoBack, "atras"), (ContextMenuAction::GoForward, "adelante"), (ContextMenuAction::Reload, "recargar"), (ContextMenuAction::CopyLink, "copiar-enlace"), (ContextMenuAction::OpenLinkInNewWebView, "abrir-enlace"), (ContextMenuAction::CopyImageLink, "copiar-imagen"), (ContextMenuAction::OpenImageInNewView, "abrir-imagen"), (ContextMenuAction::Cut, "cortar"), (ContextMenuAction::Copy, "copiar"), (ContextMenuAction::Paste, "pegar"), (ContextMenuAction::SelectAll, "todo")];
fn accion(t: &str) -> Option<ContextMenuAction> { ACCIONES.iter().find(|a| a.1 == t).map(|a| a.0) }

impl WebViewDelegate for Motor {
    fn screen_geometry(&self, _: WebView) -> Option<ScreenGeometry> { let (w, h, _) = self.tam.get(); let t = euclid::Size2D::new(w as i32, h as i32); let (p, v) = self.pantalla.get().unwrap_or((t, t)); Some(ScreenGeometry { size: p, available_size: p, window_rect: servo::DeviceIntRect::from_size(v) }) }
    fn notify_url_changed(&self, w: WebView, u: Url) { let id = self.cual(&w); self.filtro.pagina(w.id(), &u); di!("clara", id, si(self.entonar(&w, Some(&u)))); di!("url", id, u) }
    fn notify_page_title_changed(&self, w: WebView, t: Option<String>) { di!("titulo", self.cual(&w), t.unwrap_or_default()) }
    fn notify_status_text_changed(&self, w: WebView, t: Option<String>) { di!("estado", self.cual(&w), t.unwrap_or_default()) }
    fn notify_load_status_changed(&self, w: WebView, s: LoadStatus) { match s { LoadStatus::Started => {} LoadStatus::HeadParsed => { let n = self.cual(&w); self.atasco.llega(n); let a = self.avisa.clone(); let _ = std::thread::Builder::new().name("idioma".into()).spawn(move || { std::thread::sleep(Duration::from_millis(2500)); let _ = a.send(Suceso::Orden(vec!["idioma-mira".into(), n.to_string()])); }); } LoadStatus::Complete => { let n = self.cual(&w); self.mirar_idioma(n); self.atasco.llega(n); self.atasco.acaba(n, true) } LoadStatus::Stopped => self.atasco.acaba(self.cual(&w), false) } di!("carga", self.cual(&w), match s { LoadStatus::Started => 0, LoadStatus::HeadParsed => 1, LoadStatus::Complete => 2, LoadStatus::Stopped => 3 }) }
    fn notify_cursor_changed(&self, w: WebView, c: Cursor) { di!("cursor", self.cual(&w), format!("{c:?}")) }
    fn notify_new_frame_ready(&self, w: WebView) { if let Some(p) = self.p.borrow().get(&self.cual(&w)) { p.sucia.set(true) } }
    fn notify_history_changed(&self, w: WebView, v: Vec<Url>, i: usize) { di!("historia", self.cual(&w), i, v.len()) }
    fn notify_favicon_changed(&self, w: WebView) {
        let Some(i) = w.favicon() else { return }; let k = (i.width.max(i.height) / 32).max(1); let mut s = String::new(); let d = i.data();
        let bgra = matches!(i.format, PixelFormat::BGRA8); if !bgra && !matches!(i.format, PixelFormat::RGBA8) { return }
        for y in (0..i.height).step_by(k as usize) { for x in (0..i.width).step_by(k as usize) { let p = ((y * i.width + x) * 4) as usize; let Some(c) = d.get(p..p + 4) else { return }; let (r, b) = if bgra { (c[2], c[0]) } else { (c[0], c[2]) }; s += &format!("{r:02x}{:02x}{b:02x}{:02x}", c[1], c[3]) } }
        di!("icono", self.cual(&w), i.width.div_ceil(k), i.height.div_ceil(k), s)
    }
    fn notify_closed(&self, w: WebView) { let id = self.cual(&w); let p = self.p.borrow_mut().remove(&id); drop(p); di!("cerrada", id) }
    fn notify_crashed(&self, w: WebView, r: String, _: Option<String>) { di!("caida", self.cual(&w), r) }
    fn notify_fullscreen_state_changed(&self, w: WebView, c: bool) { di!("completa", self.cual(&w), si(c)) }
    fn notify_media_capture_changed(&self, w: WebView, micro: bool, camara: bool) { di!("capta", self.cual(&w), si(micro), si(camara)) }
    fn notify_media_session_event(&self, w: WebView, e: MediaSessionEvent) {
        let id = self.cual(&w); match e { MediaSessionEvent::SetMetadata(m) => di!("medio", id, "datos", m.title, m.artist), MediaSessionEvent::PlaybackStateChange(s) => di!("medio", id, "estado", si(matches!(s, MediaSessionPlaybackState::Playing))), _ => {} }
    }
    fn request_navigation(&self, w: WebView, n: NavigationRequest) {
        // Los enlaces de correo, de torrents y demás no son para el motor.
        if n.url.scheme() == "file" && w.url().is_none_or(|u| u.scheme() != "file") { eprintln!("motor-web: una web ha querido abrir un archivo del equipo"); return n.deny() } // Solo un archivo lleva a otro.
        if matches!(n.url.scheme(), "http" | "https" | "file" | "data" | "blob" | "about" | "javascript") { n.allow() } else { di!("externa", self.cual(&w), n.url); n.deny() }
    }
    fn notify_popup_blocked(&self, w: WebView, u: Option<Url>) { di!("emergente", self.cual(&w), u.map(String::from).unwrap_or_default()) }
    fn request_unload(&self, w: WebView, p: AllowOrDenyRequest) { let id = self.cual(&w); let n = self.preguntar(Pregunta::Salir(p)); di!("salir", id, n) }
    fn request_create_new(&self, padre: WebView, r: CreateNewWebViewRequest) {
        let id = 1 << 32 | self.numero(); let w = r.builder(self.gl.clone()).delegate(self.delegado()).clipboard_delegate(self.delegado()).hidpi_scale_factor(Scale::new(self.tam.get().2)).build();
        w.hide(); self.poner(id, w, None); di!("nueva", id, self.cual(&padre))
    }
    fn request_permission(&self, w: WebView, p: PermissionRequest) { let (id, q) = (self.cual(&w), format!("{:?}", p.feature())); let n = self.preguntar(Pregunta::Permiso(p)); di!("permiso", id, n, q) }
    fn request_display_media(&self, w: WebView, p: DisplayMediaRequest) { let id = self.cual(&w); let v = p.preferred() == Some(DisplaySurface::Window); let n = self.preguntar(Pregunta::Pantalla(p)); di!("pantalla", id, n, si(v)) }
    fn request_authentication(&self, w: WebView, a: AuthenticationRequest) { let (id, u, x) = (self.cual(&w), a.url().to_string(), a.for_proxy()); let n = self.preguntar(Pregunta::Clave(a)); di!("clave", id, n, u, si(x)) }
    fn show_notification(&self, w: WebView, n: Notification) { di!("aviso", self.cual(&w), n.title, n.body) }
    fn show_console_message(&self, _: WebView, _: ConsoleLogLevel, m: String) { if std::env::var_os("FERRITA_WEB_CONSOLA").is_some() { eprintln!("consola: {m}") } }
    fn show_embedder_control(&self, w: WebView, c: EmbedderControl) {
        let id = self.cual(&w).to_string();
        match c {
            EmbedderControl::SelectElement(s) => {
                let b = caja(s.position()); let varios = s.allow_select_multiple(); let e = s.selected_options(); let mut v = vec![]; let mut op = |o: &SelectElementOption, dentro: bool| v.extend([o.id.to_string(), format!("{}{}{}", if dentro { "d" } else { "" }, if o.is_disabled { "x" } else { "" }, if e.contains(&o.id) { "e" } else { "" }), o.label.clone()]);
                let mut grupos = vec![];
                for o in s.options() { match o { SelectElementOptionOrOptgroup::Option(o) => op(o, false), SelectElementOptionOrOptgroup::Optgroup { label, options } => { grupos.push((options.first().map(|o| o.id), label.clone())); for o in options { op(o, true) } } } }
                for (i, l) in grupos { if let Some(i) = i { let k = v.chunks(3).position(|c| c[0] == i.to_string()).unwrap_or(0) * 3; v.splice(k..k, ["-1".to_string(), "g".into(), l]); } }
                let n = self.preguntar(Pregunta::Lista(s)).to_string(); let mut l = vec!["lista", &id, &n]; l.extend(b.iter().map(String::as_str)); l.push(si(varios)); l.extend(v.iter().map(String::as_str)); di(&l)
            }
            EmbedderControl::ColorPicker(c) => { let b = caja(c.position()); let v = c.current_color().map_or("000000".into(), |c| format!("{:02x}{:02x}{:02x}", c.red, c.green, c.blue)); let n = self.preguntar(Pregunta::Color(c)); di!("color", id, n, b[0], b[1], b[2], b[3], v) }
            EmbedderControl::DateTimePicker(f) => {
                let b = caja(f.position()); let r = f.request().clone(); let q = match r.kind { DateTimeKind::Date => "dia", DateTimeKind::DateTime => "momento", DateTimeKind::Month => "mes", DateTimeKind::Time => "hora", DateTimeKind::Week => "semana" };
                let n = self.preguntar(Pregunta::Fecha(f)); di!("fecha", id, n, b[0], b[1], b[2], b[3], q, r.value, r.min, r.max, si(r.with_seconds))
            }
            EmbedderControl::FilePicker(f) => { let (v, d) = (f.allow_select_multiple(), f.select_directory()); let p = f.filter_patterns().iter().map(|p| p.0.clone()).collect::<Vec<_>>().join(","); let n = self.preguntar(Pregunta::Fichero(f)); di!("fichero", id, n, si(v), si(d), p) }
            EmbedderControl::SimpleDialog(d) => { let (q, m, v) = match &d { SimpleDialog::Alert(d) => ("aviso", d.message(), ""), SimpleDialog::Confirm(d) => ("confirmar", d.message(), ""), SimpleDialog::Prompt(d) => ("pedir", d.message(), d.current_value()) }; let (m, v) = (m.to_string(), v.to_string()); let n = self.preguntar(Pregunta::Dialogo(d)); di!("dialogo", id, n, q, m, v) }
            EmbedderControl::ContextMenu(m) => {
                let b = caja(m.position()); let e = m.element_info(); let mut v = vec![b[0].clone(), b[1].clone(), e.link_url.as_ref().map(Url::to_string).unwrap_or_default(), e.image_url.as_ref().map(Url::to_string).unwrap_or_default()];
                for i in m.items() { match i { ContextMenuItem::Item { action, enabled, .. } => v.push(format!("{}{}", if *enabled { "" } else { "-" }, ACCIONES.iter().find(|a| a.0 == *action).map_or("", |a| a.1))), ContextMenuItem::Separator => v.push("|".into()) } }
                let n = self.preguntar(Pregunta::Menu(m)).to_string(); let mut l = vec!["menu", &id, &n]; l.extend(v.iter().map(String::as_str)); di(&l)
            }
            EmbedderControl::InputMethod(i) => { let b = caja(i.position()); di!("escribe", id, b[0], b[1], b[2], b[3]) }
            EmbedderControl::Tooltip(t) => { let b = caja(t.position); self.pista.set(Some(t.id)); di!("pista", id, b[0], b[1], b[2], b[3], si(t.is_validation_message), t.text) }
        }
    }
    fn hide_embedder_control(&self, w: WebView, c: EmbedderControlId) {
        if self.pista.get() == Some(c) { self.pista.set(None); di!("pista", self.cual(&w)); return }
        let n = self.preguntas.borrow().iter().find(|(_, p)| match p { Pregunta::Lista(x) => x.id() == c, Pregunta::Color(x) => x.id() == c, Pregunta::Fecha(x) => x.id() == c, Pregunta::Fichero(x) => x.id() == c, Pregunta::Menu(x) => x.id() == c, _ => false }).map(|(n, _)| *n);
        if let Some(n) = n { let p = self.preguntas.borrow_mut().remove(&n); drop(p); di!("olvida", self.cual(&w), n) }
    }
}
struct Oficina(std::rc::Weak<Motor>);
impl ServoDelegate for Oficina {
    fn notify_error(&self, e: ServoError) { eprintln!("motor-web: {e:?}") }
    fn show_notification(&self, n: Notification) { di!("aviso", 0, n.title, n.body) }
    fn notify_download(&self, id: DownloadId, e: DownloadEvent) {
        let Some(m) = self.0.upgrade() else { return }; let mut b = m.bajadas.borrow_mut();
        let corta = || if let Some(s) = &*m.servo.borrow() { s.cancel_download(id) };
        match e {
            DownloadEvent::Started { webview_id, url, content_disposition, suggested_name, content_type, length, start, validator, original_url, .. } => {
                let p = webview_id.and_then(|w| m.p.borrow().iter().find(|(_, p)| p.w.id() == w).map(|(i, _)| *i)).unwrap_or(0);
                let de = bajar::Origen { url: url.to_string(), primera: original_url.map(|u| u.to_string()), marca: validator, total: length.unwrap_or(0) };
                if let Some(n) = b.sigue(id, start, de.clone()) { if matches!(n, Noticia::Para(..)) { corta() } contar(&b, n); return }
                let n = bajar::nombre(content_disposition.as_deref(), suggested_name.as_deref(), &url, content_type.as_deref());
                match b.empieza(id, &n, de) { Noticia::Empieza(n, r) => di!("descarga", p, n, r.display(), length.unwrap_or(0), 0, si(b.sabe_seguir(n)), ""), e => { contar(&b, e); corta() } }
            }
            DownloadEvent::Data(d) => match b.trozo(id, &d) { Ok(n) => if let Some(n) = n { contar(&b, n) }, Err(n) => { contar(&b, n); corta() } },
            DownloadEvent::Finished(r) => { let r = r.map_err(|e| match e { DownloadError::Status(n) => Motivo::Estado(n), e => { eprintln!("motor-web: descarga: {e:?}"); Motivo::Corte } }); if let Some(n) = b.acaba(id, r) { contar(&b, n) } }
        }
        drop(b); m.reintentos();
    }
}
/// Le cuenta a la ventana cómo va una descarga.
fn contar(b: &Bajadas<DownloadId>, n: Noticia) { match n {
    Noticia::Va(n, v) => di!("bajado", n, v, b.total(n), si(b.sabe_seguir(n))), Noticia::DeNuevo(n) => di!("denuevo", n, b.total(n), si(b.sabe_seguir(n))), Noticia::Acaba(n, r) => di!("bajada", n, 1, r.display()), Noticia::Falla(n, m) => di!("bajada", n, 0, m.clave()),
    Noticia::Para(n, m, s) => di!("parada", n, m.clave(), s.map_or(String::new(), |s| s.to_string()), si(b.sabe_seguir(n))), Noticia::Empieza(..) => {}
} }
impl Motor {
    fn seguir(&self, n: u64, persona: bool) {
        let Some(p) = self.bajadas.borrow_mut().pedir(n, persona) else { return }; let Ok(u) = Url::parse(&p.url) else { return };
        if let Some(s) = &*self.servo.borrow() { let id = s.resume_download(None, u, p.desde, p.marca); self.bajadas.borrow_mut().puesta(n, id); di!("siguiendo", n) }
    }
    /// Vuelve a pedir lo que se cortó, cuando le toca. El aviso lo da un hilo que solo duerme.
    fn reintentos(&self) {
        let c = self.bajadas.borrow_mut().calladas(); for (i, n) in c { if let Some(s) = &*self.servo.borrow() { s.cancel_download(i) } contar(&self.bajadas.borrow(), n) }
        let (v, falta) = self.bajadas.borrow().tocan(); for n in v { self.seguir(n, false) }
        let Some(f) = falta else { return }; let cuando = Instant::now() + f; if self.despierta.get().is_some_and(|t| t > Instant::now() && t <= cuando) { return }
        self.despierta.set(Some(cuando)); let a = self.avisa.clone(); let _ = std::thread::Builder::new().name("reintento".into()).spawn(move || { std::thread::sleep(f + Duration::from_millis(20)); let _ = a.send(Suceso::Despierta); });
    }
}
/// Una pestaña que se está traduciendo: sigue así al pasar a otra página en el mismo idioma.
struct EnOtroIdioma { de: String, par: Vec<PathBuf> }
#[derive(Default)] struct Traduce { p: BTreeMap<u64, EnOtroIdioma>, ayudante: Option<traduce::Ayudante>, /** La pestaña que espera una tanda. */ espera: Option<u64>, usado: Option<Instant>, /** Late mientras haya algo que mirar. */ late: bool, caidas: u32 }
impl Motor {
    /// Cómo se llama lo nuestro dentro de la página: distinto cada vez, para que ninguna web cuente con ello.
    fn llave(&self) -> &'static str { static L: std::sync::OnceLock<String> = std::sync::OnceLock::new(); L.get_or_init(|| { let mut b = [0u8; 12]; let _ = fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b)); b.iter().map(|x| format!("{x:02x}")).collect() }) }
    fn mirar_idioma(&self, id: u64) {
        let Some(w) = self.web(id) else { return }; if !w.url().is_some_and(|u| matches!(u.scheme(), "http" | "https")) { return } if self.traduce.borrow().p.contains_key(&id) { return }
        w.evaluate_javascript(include_str!("muestra.js"), move |r| if let Ok(JSValue::String(t)) = r && let Some(i) = traduce::idioma(&t) { di!("idioma", id, i) });
    }
    /// Mira si la pestaña que se ve tiene algo por traducir, y se lo pasa al ayudante.
    fn traduce_mira(&self) {
        let id = self.activa.get(); let mut t = self.traduce.borrow_mut();
        // Sin nada que hacer en un rato, el ayudante se va y devuelve su memoria.
        if t.ayudante.is_some() && t.espera.is_none() && t.usado.is_none_or(|u| u.elapsed() > Duration::from_secs(60)) { t.ayudante = None }
        if t.p.is_empty() && t.ayudante.is_none() { return } if !t.late { t.late = true; self.latir() } if t.espera.is_some() { return }
        let Some(w) = self.web(id).filter(|_| t.p.contains_key(&id)) else { return }; drop(t); let k = self.llave(); self.en_pagina(&w, id, format!("window[{k:?}]?window[{k:?}].pide():null"));
    }
    /// Ejecuta algo de lo nuestro en la página. Lo que contesta llega como una orden más: desde dentro de la respuesta no se le puede pedir otra cosa al motor.
    fn en_pagina(&self, w: &WebView, id: u64, g: String) {
        let a = self.avisa.clone(); w.evaluate_javascript(g, move |r| { let (q, l) = match r { Ok(JSValue::String(l)) => ("traduce-tanda", l), Ok(JSValue::Null | JSValue::Undefined) => ("traduce-otra", String::new()), Ok(_) => return, Err(e) => { eprintln!("motor-web: traducir: {e:?}"); return } }; let _ = a.send(Suceso::Orden(vec![q.into(), id.to_string(), l])); });
    }
    fn latir(&self) { let a = self.avisa.clone(); let _ = std::thread::Builder::new().name("traduce-late".into()).spawn(move || { std::thread::sleep(Duration::from_millis(600)); let _ = a.send(Suceso::Orden(vec!["traduce-mira".into()])); }); }
    /// Una página nueva en una pestaña que se traducía: si está en el mismo idioma, se sigue.
    fn otra_pagina(&self, id: u64) { let (Some(w), a) = (self.web(id), self.avisa.clone()) else { return }; w.evaluate_javascript(include_str!("muestra.js"), move |r| if let Ok(JSValue::String(t)) = r && let Some(i) = traduce::idioma(&t) { let _ = a.send(Suceso::Orden(vec!["traduce-idioma".into(), id.to_string(), i])); }); }
    fn traduce_idioma(&self, id: u64, i: &str) {
        let Some(de) = self.traduce.borrow().p.get(&id).map(|x| x.de.clone()) else { return }; let Some(w) = self.web(id) else { return };
        if i != de { if w.load_status() == LoadStatus::Complete { self.traduce.borrow_mut().p.remove(&id); di!("traduce", id, 0); di!("idioma", id, i) } return }
        di!("idioma", id, i); let k = self.llave(); self.en_pagina(&w, id, format!("{};window[{k:?}].pide()", include_str!("traduce.js").replace("__NOMBRE__", k).trim_end()));
    }
    fn tanda(&self, id: u64, l: String) {
        if l.is_empty() { return } let mut t = self.traduce.borrow_mut(); let Some(par) = t.p.get(&id).map(|x| x.par.clone()) else { return }; if t.espera.is_some() { return }
        if t.ayudante.as_ref().is_none_or(|a| a.par != par) {
            let a = self.avisa.clone(); let fin = move |l: Option<String>| { let mut o = vec!["traducido".to_string()]; if l.as_deref() == Some("listo") { return } o.extend(l); let _ = a.send(Suceso::Orden(o)); };
            t.ayudante = None; match traduce::Ayudante::nuevo(par, fin) { Ok(a) => t.ayudante = Some(a), Err(e) => { eprintln!("motor-web: traducir: {e}"); drop(t); return self.traduce_falla(id) } }
        }
        t.usado = Some(Instant::now()); if t.ayudante.as_mut().is_some_and(|a| a.pide(&l)) { t.espera = Some(id) }
    }
    fn traducido(&self, l: Option<&str>) {
        let mut t = self.traduce.borrow_mut(); let Some(l) = l else {
            // Se ha ido solo. Si pasaba algo con él, se intenta otra vez; a la tercera, se dice.
            let Some(id) = t.espera else { return }; t.ayudante = None; t.espera = None; t.caidas += 1; let n = t.caidas; drop(t); if n > 2 { self.traduce_falla(id) } else if let Some(w) = self.web(id) { w.evaluate_javascript(format!("void window[{0:?}]?.quita()", self.llave()), |_| {}); self.traduce_mira() } return
        };
        t.usado = Some(Instant::now()); t.caidas = 0; let Some(id) = t.espera.take() else { return }; if !t.p.contains_key(&id) { return } drop(t); let Some(w) = self.web(id) else { return };
        let k = self.llave(); di!("traduce", id, 1); self.en_pagina(&w, id, format!("window[{k:?}]?window[{k:?}].pon({l}):null"));
    }
    fn traduce_falla(&self, id: u64) { let mut t = self.traduce.borrow_mut(); t.p.remove(&id); t.caidas = 0; t.espera = None; di!("traduce", id, "mal") }
}
impl ClipboardDelegate for Motor {
    fn clear(&self, _: WebView) { di!("copiar", "") }
    fn get_text(&self, w: WebView, r: StringRequest) { let id = self.cual(&w); let n = self.preguntar(Pregunta::Pegar(r)); di!("pegar", id, n) }
    fn set_text(&self, _: WebView, t: String) { di!("copiar", t) }
}

/// Con dos tarjetas, la que usa la pantalla puede no servirle a Mesa (las de Nvidia llevan su propio controlador) y acabaría dibujando el procesador.
/// Entonces se busca otra que sí valga, y si no la hay se vuelve a empezar con el controlador de Nvidia.
fn otra_tarjeta(gl: Rc<dyn RenderingContext>, tam: PhysicalSize<u32>, ritmo: Rc<dyn RefreshDriver>) -> (Rc<dyn RenderingContext>, String) {
    let quien = |g: &Rc<dyn RenderingContext>| { let _ = g.make_current(); g.gleam_gl_api().get_string(0x1F01) }; let lenta = |d: &str| ["llvmpipe", "softpipe", "swrast"].iter().any(|x| d.contains(x));
    let d = quien(&gl); let adrede = ["LIBGL_ALWAYS_SOFTWARE", "GALLIUM_DRIVER", "FERRITA_WEB_PROCESADOR"].iter().any(|x| std::env::var_os(x).is_some_and(|v| v != "0" && v != "false"));
    let hay = fs::read_dir("/dev/dri").into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().starts_with("renderD")); if !lenta(&d) || adrede || !hay { return (gl, d) }
    if let Ok(g) = SoftwareRenderingContext::new_with_any_graphics_card(tam, Some(ritmo)) { let g: Rc<dyn RenderingContext> = Rc::new(g); let n = quien(&g); if !lenta(&n) { eprintln!("motor-web: dibuja otra tarjeta: {n}"); return (g, n) } }
    if std::path::Path::new("/usr/share/glvnd/egl_vendor.d/10_nvidia.json").exists() && std::env::var_os("FERRITA_WEB_NVIDIA").is_none() && let Some(v) = std::env::var_os("__EGL_VENDOR_LIBRARY_DIRS") {
        // El mismo programa, con las mismas entradas y salidas, pero mirando primero el controlador de Nvidia.
        let v = v.to_string_lossy().into_owned(); let g = std::env::var("GBM_BACKENDS_PATH").unwrap_or_default(); let orden = fs::read("/proc/self/cmdline").unwrap_or_default(); let o: Vec<String> = orden.split(|b| *b == 0).filter(|x| !x.is_empty()).map(|x| String::from_utf8_lossy(x).into_owned()).collect();
        if let Some((p, a)) = o.split_first() { let e = std::os::unix::process::CommandExt::exec(std::process::Command::new(p).args(a).env("FERRITA_WEB_NVIDIA", "1").env("__EGL_VENDOR_LIBRARY_DIRS", format!("/usr/share/glvnd/egl_vendor.d:{v}")).env("GBM_BACKENDS_PATH", format!("{g}:/usr/lib/gbm"))); eprintln!("motor-web: no he podido volver a empezar con Nvidia: {e}"); }
    }
    let _ = gl.make_current(); (gl, d)
}

/// Al dejar de compartir la pantalla, se cierra la conversación con el escritorio y su hilo termina.
struct Corta(std::os::unix::net::UnixStream);
impl Drop for Corta { fn drop(&mut self) { let _ = self.0.shutdown(std::net::Shutdown::Both); } }
fn compartir(que: &str, mut da: servo::ScreenFrameSink) -> Result<Box<dyn std::any::Any + Send>, String> {
    let mut p = pantalla::Pantalla::abrir(&format!("compartir {que}")).map_err(|e| e.to_string())?; let c = Corta(p.llave().map_err(|e| e.to_string())?);
    std::thread::Builder::new().name("pantalla".into()).spawn(move || { while let Some(t) = p.proxima() { let f = ScreenFrame { width: t.0, height: t.1, data: p.px(t).to_vec() }; p.otra(); if !da(Some(f)) { return } } da(None); }).map_err(|e| e.to_string())?; Ok(Box::new(c))
}

/// Lo que guarda la ventana en la misma carpeta: lo borra ella si toca.
const DE_LA_VENTANA: [&str; 5] = ["bajadas", "historial", "pestanas", "borrado", "cookie_jar.lock"];
/// Quita todo lo que han guardado las webs. Si hay otra ventana abierta, su motor ve que las cookies ya no están y las olvida también.
fn vaciar(d: &std::path::Path) { for e in fs::read_dir(d).into_iter().flatten().flatten() { if DE_LA_VENTANA.iter().any(|x| e.file_name() == *x) { continue } let p = e.path(); let r = if e.file_type().is_ok_and(|t| t.is_dir()) { fs::remove_dir_all(&p) } else { fs::remove_file(&p) }; if let Err(x) = r { eprintln!("motor-web: {}: {x}", p.display()) } } }

/// Lo que se ve antes de que haya página, del color del tema: en oscuro, nada de fogonazos blancos.
fn fondo(t: Theme) {
    let mut p = servo::prefs::get().clone(); p.shell_background_color_rgba = if t == Theme::Light { [1., 1., 1., 1.] } else { [18. / 255., 22. / 255., 26. / 255., 1.] };
    servo::prefs::set(p);
}

/// Lee las listas de anuncios: las que vienen con Ferrita y las que la ventana haya bajado después.
fn cargar(f: &std::sync::Arc<filtro::Filtro>, avisa: Option<Box<dyn FnOnce() + Send>>) {
    /* En privado, la casa es una de usar y tirar; las listas no dicen nada de lo que se visita y valen las de siempre. */ let casa = PathBuf::from(std::env::var("FERRITA_WEB_CASA").or(std::env::var("HOME")).unwrap_or("/".into())); let serie = std::env::var_os("FERRITA_WEB_FILTROS").map_or("/usr/lib/ferrita/web/filtros".into(), PathBuf::from);
    f.cargar(vec![casa.join(".local/share/ferrita/filtros"), serie], casa.join(".cache/ferrita/filtros"), move || if let Some(a) = avisa { a() })
}
fn main() {
    let a: Vec<String> = std::env::args().collect(); if a.get(1).is_some_and(|x| x == "traducir") { std::process::exit(traduce::ayudante(&a[2..])) }
    caida::vigilar(); let casa = PathBuf::from(std::env::var("HOME").unwrap_or("/".into()));
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let datos = casa.join(".local/share/ferrita/web"); let _ = fs::create_dir_all(&datos); let _ = fs::set_permissions(&datos, std::os::unix::fs::PermissionsExt::from_mode(0o700)); // Aquí están las sesiones de las webs.
   
    // La memoria compartida: la carpeta del usuario en la RAM, que nadie más puede leer.
    let carpeta = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_dir()).unwrap_or("/dev/shm".into());
    let bajadas = std::env::var_os("FERRITA_WEB_DESCARGAS").map(PathBuf::from).unwrap_or_else(|| casa.join("Descargas"));
    let (tx, rx) = channel(); let avisa = tx.clone();
    let latido = latido::Latido::nuevo(); let l2 = latido.clone(); let ritmo: Rc<dyn RefreshDriver> = Rc::new(latido);
    let tam = PhysicalSize::new(1024, 700);
    // La tarjeta gráfica si se puede; si no, el procesador.
    let r2 = ritmo.clone(); let gl: Rc<dyn RenderingContext> = match SoftwareRenderingContext::new_with_graphics_card(tam, Some(ritmo.clone())).or_else(|e| { eprintln!("motor-web: sin tarjeta gráfica ({e:?}), dibujo con el procesador"); SoftwareRenderingContext::new_with_refresh_driver(tam, ritmo) }) { Ok(g) => Rc::new(g), Err(e) => { di!("error", format!("{e:?}")); std::process::exit(1) } };
    let (gl, dibuja) = otra_tarjeta(gl, tam, r2);
    // Detrás de lo anterior, que puede volver a empezar el programa: lo que ya se hubiera leído de la ventana se perdería.
    let t2 = tx.clone(); std::thread::spawn(move || { for l in std::io::stdin().lock().lines() { let Ok(l) = l else { break }; if l == "pulso" { l2.pulso(); continue } if t2.send(Suceso::Orden(partir(&l))).is_err() { break } } let _ = t2.send(Suceso::Fin);
        // La ventana se ha ido. Si el hilo principal está atascado no verá el aviso: sin esto, el motor se quedaría vivo para siempre.
        std::thread::sleep(Duration::from_secs(10)); unsafe { libc::_exit(0) } });
    let mut p = Preferences::default(); p.layout_scrollbars_enabled = true; p.layout_dark_pages_enabled = true; p.dom_serviceworker_enabled = true; p.dom_webrtc_enabled = true; p.shell_background_color_rgba = [18. / 255., 22. / 255., 26. / 255., 1.];
    for x in a.iter().filter_map(|x| x.strip_prefix("--pref=")) { let (k, v) = x.split_once('=').unwrap_or((x, "true")); p.set_value(k, PrefValue::from_booleanish_str(v)) }
    let claras = Claras::leer(datos.join("claras"));
    let opts = Opts { config_dir: Some(datos.clone()), certificate_path: std::env::var("FERRITA_WEB_CERTIFICADOS").ok(), ..Default::default() };
    let filtro = filtro::Filtro::nuevo(datos.join("anuncios")); { let a = tx.clone(); cargar(&filtro, Some(Box::new(move || { let _ = a.send(Suceso::Despierta); }))) } servo::set_content_filter(Box::new(filtro::Puesto(filtro.clone())));
    let servo = ServoBuilder::default().opts(opts).preferences(p).event_loop_waker(Box::new(Despertador(tx))).build();
    let m = Rc::new(Motor { servo: RefCell::new(Some(servo)), gl, p: Default::default(), activa: Cell::new(0), lienzo: Default::default(), preguntas: Default::default(), n: Cell::new(0), pista: Cell::new(None), carpeta, limpia: Cell::new(false), tam: Cell::new((1024, 700, 1.)), traduce: Default::default(), pantalla: Cell::new(None), tema: Cell::new(None), bajadas: RefCell::new(Bajadas::nueva(bajadas, std::env::var_os("FERRITA_WEB_CASA").is_none().then(|| datos.join("bajadas")))), avisa: avisa.clone(), despierta: Cell::new(None), claras: RefCell::new(claras), filtro, datos, yo: Default::default(), directo: Default::default(), cauce: std::env::var("FERRITA_WEB_CAUCE").ok().and_then(|x| x.parse().ok()), atasco: Atasco::vigilar(casa.join(".cache/ferrita/web-atasco.txt")) });
    m.atasco.nota("dibuja", dibuja);
    *m.yo.borrow_mut() = Rc::downgrade(&m); if let Some(s) = &*m.servo.borrow() { s.set_delegate(Rc::new(Oficina(Rc::downgrade(&m)))) } servo::set_screen_capturer(Box::new(compartir)); di!("listo", env!("CARGO_PKG_VERSION"));
    { let mut b = m.bajadas.borrow_mut(); for (n, r, va, t, c) in b.recoger() { di!("descarga", 0, n, r.display(), t, va, si(b.sabe_seguir(n)), c) } }
    // Un fallo en esta parte se llevaba por delante todas las pestañas. Ahora se apunta y se sigue; si se repite, se cierra solo la página que se ve.
    // Sin los hilos de WebRender no se puede dibujar nada más: entonces lo mejor es empezar de nuevo cuanto antes, y la ventana repone las pestañas.
    let antes = std::panic::take_hook(); std::panic::set_hook(Box::new(move |i| { antes(i); if std::thread::current().name().is_some_and(|n| n.starts_with("WR")) { eprintln!("motor-web: se ha roto el dibujo, vuelvo a empezar"); std::thread::sleep(Duration::from_millis(1200)); unsafe { libc::_exit(70) } } }));
    let mut fallos: Vec<Instant> = vec![]; let mut quitadas = 0;
    let mut salvo = |f: &mut dyn FnMut() -> bool| -> bool { match catch_unwind(AssertUnwindSafe(f)) { Ok(x) => x, Err(_) => {
        fallos.retain(|t| t.elapsed() < Duration::from_secs(10)); fallos.push(Instant::now()); eprintln!("motor-web: FALLO en el hilo principal, sigo ({} en 10 s)", fallos.len()); let _ = avisa.send(Suceso::Despierta);
        if fallos.len() > 12 {
            fallos.clear(); quitadas += 1; let id = m.activa.get(); if quitadas > 5 || id == 0 { eprintln!("motor-web: demasiados fallos seguidos"); unsafe { libc::_exit(70) } }
            di!("caida", id, "se ha estropeado al dibujarla"); let _ = catch_unwind(AssertUnwindSafe(|| { let p = m.p.borrow_mut().remove(&id); drop(p) }));
        }
        true
    } } };
    'todo: loop {
        m.atasco.vuelta(false); let Ok(mut s) = rx.recv() else { break }; m.atasco.vuelta(true);
        // Se atiende todo lo que haya llegado antes de dar una vuelta al motor.
        loop { match s { Suceso::Orden(o) => if !salvo(&mut || m.orden(&o)) { break 'todo }, Suceso::Fin => break 'todo, Suceso::Despierta => {} } match rx.try_recv() { Ok(x) => s = x, Err(_) => break } }
        salvo(&mut || { if let Some(s) = &*m.servo.borrow() { s.spin_event_loop() } true });
        for (w, si_, n) in m.filtro.novedades() { let id = m.p.borrow().iter().find(|(_, p)| p.w.id() == w).map(|(i, _)| *i); if let Some(id) = id { di!("anuncios", id, si(si_), n) } }
        salvo(&mut || { m.reintentos(); true });
        salvo(&mut || { m.dibujar(); true });
    }
    // Cierre ordenado: así se guardan las cookies y los datos de las webs.
    m.p.borrow_mut().clear(); m.preguntas.borrow_mut().clear(); m.lienzo.borrow_mut().take(); m.bajadas.borrow_mut().cerrar();
    let s = m.servo.borrow_mut().take(); drop(s); if m.limpia.get() { vaciar(&m.datos) } std::thread::sleep(Duration::from_millis(50)); unsafe { libc::_exit(0) }
}
#[allow(unused)] type Medidas = (CSSPixel, DeviceIndependentPixel);
