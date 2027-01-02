//! Las páginas, de la tarjeta gráfica a la pantalla sin copiarlas.
//!
//! El motor pinta en unas imágenes de la tarjeta («hojas») y a la ventana solo le pasa sus descriptores, una vez, por un
//! zócalo aparte. Después basta con decir qué hoja toca. Si algo de esto no se puede, se sigue como siempre: leyendo la
//! imagen y dejándola en memoria compartida.
use gleam::gl::{self, Gl};
use std::{ffi::{c_char, c_void, CStr, CString}, fs::File, os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd}, ptr::null_mut, rc::Rc};

type P = *mut c_void;
/// Azul, verde, rojo y nada: el formato de siempre de las pantallas.
const XR24: u32 = 0x34325258;
/// Una se ve, otra espera a verse y en la tercera se pinta.
pub const HOJAS: usize = 3;

struct Bib(P);
impl Bib {
    fn abrir(n: &CStr) -> Option<Self> { let p = unsafe { libc::dlopen(n.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) }; (!p.is_null()).then_some(Self(p)) }
    fn f<T: Copy>(&self, n: &CStr) -> Option<T> { let p = unsafe { libc::dlsym(self.0, n.as_ptr()) }; (!p.is_null()).then(|| unsafe { std::mem::transmute_copy(&p) }) }
}
struct Egl { pantalla: P, imagen: unsafe extern "C" fn(P, P, u32, P, *const i32) -> P, romper: unsafe extern "C" fn(P, P) -> u32, a_textura: unsafe extern "C" fn(u32, P), modifs: unsafe extern "C" fn(P, i32, i32, *mut u64, *mut u32, *mut i32) -> u32, nodo: CString }
impl Egl {
    /// La del contexto que está puesto ahora.
    fn actual() -> Result<Self, &'static str> { unsafe {
        let b = Bib::abrir(c"libEGL.so.1").ok_or("no hay EGL")?;
        let pantalla: unsafe extern "C" fn() -> P = b.f(c"eglGetCurrentDisplay").ok_or("EGL sin pantalla")?; let d = pantalla(); if d.is_null() { return Err("no se dibuja con EGL") }
        let dir: unsafe extern "C" fn(*const c_char) -> P = b.f(c"eglGetProcAddress").ok_or("EGL incompleto")?;
        macro_rules! f { ($n:literal) => { { let p = dir($n.as_ptr()); if p.is_null() { return Err("a EGL le falta una función") } std::mem::transmute(p) } } }
        // El nodo de la tarjeta con la que se está dibujando.
        let aparato: unsafe extern "C" fn(P, i32, *mut isize) -> u32 = f!(c"eglQueryDisplayAttribEXT"); let texto: unsafe extern "C" fn(P, i32) -> *const c_char = f!(c"eglQueryDeviceStringEXT");
        let mut a = 0isize; if aparato(d, 0x322C, &mut a) == 0 || a == 0 { return Err("EGL no dice qué tarjeta usa") }
        let t = texto(a as P, 0x3377); if t.is_null() { return Err("no se dibuja con una tarjeta") }
        Ok(Egl { pantalla: d, imagen: f!(c"eglCreateImageKHR"), romper: f!(c"eglDestroyImageKHR"), a_textura: f!(c"glEGLImageTargetTexture2DOES"), modifs: f!(c"eglQueryDmaBufModifiersEXT"), nodo: CStr::from_ptr(t).to_owned() })
    } }
}
struct Gbm { _nodo: File, d: P, crear: unsafe extern "C" fn(P, u32, u32, u32, *const u64, u32, u32) -> P, tirar: unsafe extern "C" fn(P), fd: unsafe extern "C" fn(P, i32) -> i32, planos: unsafe extern "C" fn(P) -> i32, modif: unsafe extern "C" fn(P) -> u64, paso: unsafe extern "C" fn(P, i32) -> u32, desde: unsafe extern "C" fn(P, i32) -> u32, cerrar: unsafe extern "C" fn(P) }
impl Gbm {
    fn abrir(nodo: &CStr) -> Result<Self, &'static str> {
        let f = File::options().read(true).write(true).open(nodo.to_str().map_err(|_| "nodo raro")?).map_err(|_| "no se puede abrir la tarjeta")?; let b = Bib::abrir(c"libgbm.so.1").ok_or("no hay GBM")?;
        let nuevo: unsafe extern "C" fn(i32) -> P = b.f(c"gbm_create_device").ok_or("GBM incompleto")?; let e = "GBM incompleto";
        let mut g = Gbm { d: null_mut(), crear: b.f(c"gbm_bo_create_with_modifiers2").ok_or(e)?, tirar: b.f(c"gbm_bo_destroy").ok_or(e)?, fd: b.f(c"gbm_bo_get_fd_for_plane").ok_or(e)?, planos: b.f(c"gbm_bo_get_plane_count").ok_or(e)?, modif: b.f(c"gbm_bo_get_modifier").ok_or(e)?, paso: b.f(c"gbm_bo_get_stride_for_plane").ok_or(e)?, desde: b.f(c"gbm_bo_get_offset").ok_or(e)?, cerrar: b.f(c"gbm_device_destroy").ok_or(e)?, _nodo: f };
        g.d = unsafe { nuevo(g._nodo.as_raw_fd()) }; if g.d.is_null() { return Err("GBM no admite esta tarjeta") } Ok(g)
    }
}
impl Drop for Gbm { fn drop(&mut self) { if !self.d.is_null() { unsafe { (self.cerrar)(self.d) } } } }

struct Hoja { bo: P, img: P, tex: u32, fbo: u32, pub ocupada: bool }
/// Lo que la ventana necesita saber de unas hojas nuevas, y sus descriptores.
pub struct Parte { pub fds: Vec<OwnedFd>, pub linea: Vec<String> }
pub struct Directo { gl: Rc<dyn Gl>, e: Egl, g: Gbm, sabe: Vec<u64>, h: Vec<Hoja>, pub vez: u64, w: u32, alto: u32, vista: bool }
impl Directo {
    /// `sabe`: los modos de guardar la imagen que entiende el escritorio.
    pub fn nuevo(gl: Rc<dyn Gl>, sabe: &[u64]) -> Result<Self, String> {
        let e = Egl::actual()?; let g = Gbm::abrir(&e.nodo)?; let mut v = vec![0u64; 256]; let mut x = vec![0u32; 256]; let mut n = 0;
        if unsafe { (e.modifs)(e.pantalla, XR24 as i32, 256, v.as_mut_ptr(), x.as_mut_ptr(), &mut n) } == 0 { return Err("EGL no dice qué modos admite".into()) }
        // Los que solo se pueden leer no valen para pintar.
        let sabe: Vec<u64> = v.iter().zip(&x).take(n as usize).filter(|(m, x)| **x == 0 && sabe.contains(m)).map(|(m, _)| *m).collect(); if sabe.is_empty() { return Err("el motor y el escritorio no comparten ningún modo".into()) }
        Ok(Self { gl, e, g, sabe, h: vec![], vez: 0, w: 0, alto: 0, vista: false })
    }
    /// La tarjeta que dibuja, y si comparte con el escritorio algún modo propio de la marca: si no, casi seguro que son dos tarjetas distintas.
    pub fn como(&self) -> String { format!("{}, {} modos en común, {}", self.e.nodo.to_string_lossy(), self.sabe.len(), if self.sabe.iter().any(|m| m >> 56 != 0) { "la misma tarjeta que el escritorio" } else { "quizá otra tarjeta que la del escritorio" }) }
    /// Deja unas hojas de ese tamaño. Si son nuevas, devuelve lo que hay que mandar.
    pub fn medir(&mut self, w: u32, h: u32) -> Result<Option<Parte>, String> {
        if (self.w, self.alto) == (w, h) && !self.h.is_empty() { return Ok(None) }
        self.vaciar(); (self.w, self.alto) = (w, h); self.vez += 1; self.vista = false; let mut p = Parte { fds: vec![], linea: vec!["hojas".into(), self.vez.to_string(), w.to_string(), h.to_string(), XR24.to_string()] };
        for i in 0..HOJAS { unsafe {
            let bo = (self.g.crear)(self.g.d, w, h, XR24, self.sabe.as_ptr(), self.sabe.len() as u32, 4); if bo.is_null() { return Err(format!("GBM no da una imagen de {w}x{h}: {}", std::io::Error::last_os_error())) }
            let mut x = Hoja { bo, img: null_mut(), tex: 0, fbo: 0, ocupada: false }; let (m, n) = ((self.g.modif)(bo), (self.g.planos)(bo)); if i == 0 { p.linea.extend([m.to_string(), n.to_string()]) }
            let mut a = vec![0x3057, w as i32, 0x3056, h as i32, 0x3271, XR24 as i32]; const PLANO: [[i32; 5]; 4] = [[0x3272, 0x3273, 0x3274, 0x3443, 0x3444], [0x3275, 0x3276, 0x3277, 0x3445, 0x3446], [0x3278, 0x3279, 0x327A, 0x3447, 0x3448], [0x3440, 0x3441, 0x3442, 0x3449, 0x344A]];
            for k in 0..n.clamp(0, 4) { let fd: RawFd = (self.g.fd)(bo, k); if fd < 0 { self.h.push(x); return Err("la imagen no se puede compartir".into()) } let fd = OwnedFd::from_raw_fd(fd); let (d, s) = ((self.g.desde)(bo, k), (self.g.paso)(bo, k)); let q = PLANO[k as usize]; a.extend([q[0], fd.as_raw_fd(), q[1], d as i32, q[2], s as i32, q[3], m as u32 as i32, q[4], (m >> 32) as i32]); p.linea.extend([d.to_string(), s.to_string()]); p.fds.push(fd) }
            a.push(0x3038); x.img = (self.e.imagen)(self.e.pantalla, null_mut(), 0x3270, null_mut(), a.as_ptr()); if x.img.is_null() { self.h.push(x); return Err("EGL no admite la imagen de GBM".into()) }
            x.tex = self.gl.gen_textures(1)[0]; self.gl.bind_texture(gl::TEXTURE_2D, x.tex); for f in [gl::TEXTURE_MIN_FILTER, gl::TEXTURE_MAG_FILTER] { self.gl.tex_parameter_i(gl::TEXTURE_2D, f, gl::NEAREST as i32) } (self.e.a_textura)(gl::TEXTURE_2D, x.img); self.gl.bind_texture(gl::TEXTURE_2D, 0);
            let mut antes = [0]; self.gl.get_integer_v(gl::FRAMEBUFFER_BINDING, &mut antes); x.fbo = self.gl.gen_framebuffers(1)[0]; self.gl.bind_framebuffer(gl::FRAMEBUFFER, x.fbo); self.gl.framebuffer_texture_2d(gl::FRAMEBUFFER, gl::COLOR_ATTACHMENT0, gl::TEXTURE_2D, x.tex, 0);
            let bien = self.gl.check_frame_buffer_status(gl::FRAMEBUFFER) == gl::FRAMEBUFFER_COMPLETE; self.gl.bind_framebuffer(gl::FRAMEBUFFER, antes[0] as u32); self.h.push(x); if !bien { return Err("no se puede pintar en la imagen de GBM".into()) }
        } }
        while self.gl.get_error() != gl::NO_ERROR {} Ok(Some(p))
    }
    pub fn libre(&self) -> Option<usize> { self.h.iter().position(|h| !h.ocupada) }
    /// La próxima vez se hacen hojas nuevas.
    pub fn renovar(&mut self) { self.w = 0 }
    pub fn soltar(&mut self, vez: u64, k: usize) { if vez == self.vez && let Some(h) = self.h.get_mut(k) { h.ocupada = false } }
    /// Copia, dentro de la tarjeta, lo que se acaba de pintar en el marco que está puesto. Va dándole la vuelta: OpenGL empieza por abajo y la pantalla por arriba.
    pub fn estampar(&mut self, k: usize) -> bool {
        let g = &self.gl; let mut antes = [0]; unsafe { g.get_integer_v(gl::FRAMEBUFFER_BINDING, &mut antes) } let (w, h) = (self.w as i32, self.alto as i32);
        g.disable(gl::SCISSOR_TEST); g.bind_framebuffer(gl::READ_FRAMEBUFFER, antes[0] as u32); g.bind_framebuffer(gl::DRAW_FRAMEBUFFER, self.h[k].fbo);
        g.blit_framebuffer(0, 0, w, h, 0, h, w, 0, gl::COLOR_BUFFER_BIT, gl::NEAREST); g.bind_framebuffer(gl::FRAMEBUFFER, antes[0] as u32); self.h[k].ocupada = true;
        // El escritorio no espera a la tarjeta: la hoja se le da ya terminada. Sin leer nada, son un par de milisegundos.
        let s = g.fence_sync(gl::SYNC_GPU_COMMANDS_COMPLETE, 0); g.client_wait_sync(s, gl::SYNC_FLUSH_COMMANDS_BIT, 200_000_000); g.delete_sync(s);
        // La primera de cada tamaño se mira por encima: si lo copiado no es lo pintado, mejor el camino de siempre.
        if std::mem::replace(&mut self.vista, true) { return true }
        let g = &self.gl; let mut bien = true; let mut suma = 0u32;
        for i in 0..16 { let (x, y) = ((w - 1) * (i * 7 % 16) / 15, (h - 1) * i / 15); let a = g.read_pixels(x, y, 1, 1, gl::RGBA, gl::UNSIGNED_BYTE); g.bind_framebuffer(gl::READ_FRAMEBUFFER, self.h[k].fbo); let b = g.read_pixels(x, h - 1 - y, 1, 1, gl::RGBA, gl::UNSIGNED_BYTE); g.bind_framebuffer(gl::READ_FRAMEBUFFER, antes[0] as u32); bien &= a[..3] == b[..3]; suma += a[0] as u32 + a[1] as u32 + a[2] as u32 }
        if std::env::var_os("FERRITA_WEB_CONSOLA").is_some() { eprintln!("motor-web: hoja {w}x{h}, igual: {bien}, luz {suma}") } bien
    }
    fn vaciar(&mut self) { for h in self.h.drain(..) { unsafe { if h.fbo != 0 { self.gl.delete_framebuffers(&[h.fbo]) } if h.tex != 0 { self.gl.delete_textures(&[h.tex]) } if !h.img.is_null() { (self.e.romper)(self.e.pantalla, h.img); } (self.g.tirar)(h.bo) } } }
}
impl Drop for Directo { fn drop(&mut self) { self.vaciar() } }

/// Manda unos descriptores por un zócalo. El otro lado los recoge con `recoger`, de `cauce.rs`.
pub fn mandar(z: RawFd, fds: &[OwnedFd]) -> bool { super::cauce::mandar(z, &fds.iter().map(|f| f.as_raw_fd()).collect::<Vec<_>>()) }
