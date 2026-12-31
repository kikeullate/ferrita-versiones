//! Si el motor se cae, dice por la salida de errores en qué biblioteca ha sido. La ventana lo lee para saber qué evitar.
use std::{ffi::{c_int, c_void, CStr}, ptr::null_mut};
unsafe extern "C" { fn backtrace(b: *mut *mut c_void, n: c_int) -> c_int; }
const SENALES: [c_int; 5] = [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE, libc::SIGABRT];

/// Una línea hecha sin pedir memoria, que puede estar rota.
struct Linea([u8; 400], usize);
impl Linea {
    fn pon(&mut self, t: &[u8]) { for b in t { if self.1 < self.0.len() - 1 { self.0[self.1] = *b; self.1 += 1 } } }
    fn hexa(&mut self, n: usize) { self.pon(b"0x"); let mut k = 60; while k > 0 && n >> k == 0 { k -= 4 } loop { self.pon(&[b"0123456789abcdef"[n >> k & 15]]); if k == 0 { break } k -= 4 } }
    fn di(mut self) { self.0[self.1] = b'\n'; unsafe { libc::write(2, self.0.as_ptr().cast(), self.1 + 1); } }
}
extern "C" fn cae(s: c_int, i: *mut libc::siginfo_t, _: *mut c_void) {
    unsafe {
        // Si contarlo también falla, se cae sin más.
        for x in SENALES { libc::signal(x, libc::SIG_DFL); }
        let mut l = Linea([0; 400], 0); let mut h = [0u8; 16]; libc::prctl(libc::PR_GET_NAME, h.as_mut_ptr());
        l.pon(b"motor-web: CAIDA "); l.pon(match s { libc::SIGSEGV => b"SIGSEGV", libc::SIGBUS => b"SIGBUS", libc::SIGILL => b"SIGILL", libc::SIGFPE => b"SIGFPE", _ => b"SIGABRT" });
        l.pon(b" en el hilo "); l.pon(CStr::from_ptr(h.as_ptr().cast()).to_bytes()); if s != libc::SIGABRT { l.pon(b", direccion "); l.hexa((*i).si_addr() as usize); } l.di();
        let mut v = [null_mut(); 40]; let n = backtrace(v.as_mut_ptr(), 40).max(0) as usize;
        for p in &v[..n.min(40)] {
            let mut d: libc::Dl_info = std::mem::zeroed(); let mut l = Linea([0; 400], 0); l.pon(b"motor-web: por ");
            if libc::dladdr(*p, &mut d) != 0 && !d.dli_fname.is_null() { let f = CStr::from_ptr(d.dli_fname).to_bytes(); l.pon(f.rsplit(|b| *b == b'/').next().unwrap_or(f)); l.pon(b"+"); l.hexa(*p as usize - d.dli_fbase as usize); if !d.dli_sname.is_null() { l.pon(b" "); l.pon(CStr::from_ptr(d.dli_sname).to_bytes()) } } else { l.hexa(*p as usize) }
            l.di();
        }
        libc::raise(s);
    }
}
/// Antes que SpiderMonkey, que usa SIGSEGV para WebAssembly y pasa las que no son suyas.
pub fn vigilar() {
    unsafe {
        // La primera vez carga una biblioteca, y dentro de una señal no se puede.
        let mut v = [null_mut(); 2]; backtrace(v.as_mut_ptr(), 2);
        let mut a: libc::sigaction = std::mem::zeroed(); a.sa_sigaction = cae as *const () as usize; a.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_NODEFER; libc::sigemptyset(&mut a.sa_mask);
        for s in SENALES { libc::sigaction(s, &a, null_mut()); }
    }
}
