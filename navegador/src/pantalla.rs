//! Recibe de `malla`, el escritorio, la imagen de un monitor o de una ventana. Lo usan el motor, para las videollamadas, y la ventana del
//! navegador, para las miniaturas. Cómo se habla está explicado en `sistema/malla/src/compartir.rs`.
use std::{io::{self, Read, Write}, os::{fd::{AsRawFd, FromRawFd, OwnedFd}, unix::net::UnixStream}};

pub struct Pantalla { s: UnixStream, p: *const u8, n: usize, entra: Vec<u8> }
unsafe impl Send for Pantalla {}
impl Drop for Pantalla { fn drop(&mut self) { unsafe { libc::munmap(self.p as *mut _, self.n); } } }

fn mal(t: impl Into<String>) -> io::Error { io::Error::other(t.into()) }
impl Pantalla {
    /// `orden`: «compartir» o «mirar», y detrás «monitor N» o «ventana N».
    pub fn abrir(orden: &str) -> io::Result<Self> {
        let d = std::env::var("XDG_RUNTIME_DIR").map_err(|_| mal("sin escritorio"))?; let mut s = UnixStream::connect(format!("{d}/pantalla.sock"))?;
        s.set_read_timeout(Some(std::time::Duration::from_secs(5)))?; s.write_all(format!("{orden}\n").as_bytes())?;
        // Solo la primera línea, que es la que trae la memoria: lo de detrás ya son imágenes.
        let (mut b, mut c) = ([0u8; 3], [0u64; 4]);
        let f = unsafe {
            let mut i = libc::iovec { iov_base: b.as_mut_ptr().cast(), iov_len: 3 }; let mut m: libc::msghdr = std::mem::zeroed(); m.msg_iov = &mut i; m.msg_iovlen = 1; m.msg_control = c.as_mut_ptr().cast(); m.msg_controllen = size_of_val(&c) as _;
            if libc::recvmsg(s.as_raw_fd(), &mut m, libc::MSG_CMSG_CLOEXEC) < 0 { return Err(io::Error::last_os_error()) }
            let h = libc::CMSG_FIRSTHDR(&m); (!h.is_null() && (*h).cmsg_level == libc::SOL_SOCKET && (*h).cmsg_type == libc::SCM_RIGHTS).then(|| OwnedFd::from_raw_fd(libc::CMSG_DATA(h).cast::<i32>().read_unaligned()))
        };
        let Some(f) = f else { let mut t = String::new(); s.read_to_string(&mut t).ok(); return Err(mal(format!("el escritorio dice: {}", t.trim()))) }; if &b != b"si\n" { return Err(mal("respuesta rara")) }
        let n = std::fs::File::from(f.try_clone()?).metadata()?.len() as usize; let p = unsafe { libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ, libc::MAP_SHARED, f.as_raw_fd(), 0) }; if p == libc::MAP_FAILED { return Err(io::Error::last_os_error()) }
        s.set_read_timeout(None)?; Ok(Self { s, p: p.cast(), n, entra: vec![] })
    }
    /// Para cortar desde fuera: al cerrarlo, `proxima` deja de esperar.
    #[allow(dead_code)] pub fn llave(&self) -> io::Result<UnixStream> { self.s.try_clone() }
    /// Espera a la próxima imagen. `None` si ya no habrá más.
    pub fn proxima(&mut self) -> Option<(u32, u32)> {
        loop {
            if let Some(i) = self.entra.iter().position(|b| *b == b'\n') { let l: Vec<u8> = self.entra.drain(..=i).collect(); let l = String::from_utf8_lossy(&l); let mut p = l.split_whitespace(); if p.next() != Some("imagen") { return None } let (w, h): (u32, u32) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?); return (w > 0 && h > 0 && w as usize * h as usize * 4 <= self.n).then_some((w, h)) }
            let mut b = [0; 256]; match self.s.read(&mut b) { Ok(n) if n > 0 => self.entra.extend(&b[..n]), Err(e) if e.kind() == io::ErrorKind::Interrupted => {} _ => return None }
        }
    }
    /// La imagen que ha anunciado `proxima`, en BGRX. No cambia hasta que se pide otra.
    pub fn px(&self, (w, h): (u32, u32)) -> &[u8] { unsafe { std::slice::from_raw_parts(self.p, w as usize * h as usize * 4) } }
    #[allow(dead_code)] pub fn otra(&mut self) { let _ = self.s.write_all(b"otra\n"); }
}
