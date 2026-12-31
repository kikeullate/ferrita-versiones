//! Descriptores por un zócalo, entre el motor y la ventana. Lo comparten los dos.
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
const MAX: usize = 16;
#[repr(C, align(8))] struct Sitio([u8; 128]);

#[allow(dead_code)] pub fn mandar(z: RawFd, f: &[RawFd]) -> bool { unsafe {
    if f.is_empty() || f.len() > MAX { return false } let mut b = [f.len() as u8]; let mut v = libc::iovec { iov_base: b.as_mut_ptr().cast(), iov_len: 1 }; let mut c = Sitio([0; 128]); let n = size_of_val(f) as u32;
    let mut m: libc::msghdr = std::mem::zeroed(); m.msg_iov = &mut v; m.msg_iovlen = 1; m.msg_control = c.0.as_mut_ptr().cast(); m.msg_controllen = libc::CMSG_SPACE(n) as _;
    let h = libc::CMSG_FIRSTHDR(&m); (*h).cmsg_level = libc::SOL_SOCKET; (*h).cmsg_type = libc::SCM_RIGHTS; (*h).cmsg_len = libc::CMSG_LEN(n) as _; std::ptr::copy_nonoverlapping(f.as_ptr(), libc::CMSG_DATA(h).cast(), f.len());
    libc::sendmsg(z, &m, libc::MSG_NOSIGNAL) == 1
} }
/// Los del siguiente envío. Quien los manda lo hace antes de avisar, así que ya deben estar.
#[allow(dead_code)] pub fn recoger(z: RawFd) -> Vec<OwnedFd> { unsafe {
    let mut b = [0u8]; let mut v = libc::iovec { iov_base: b.as_mut_ptr().cast(), iov_len: 1 }; let mut c = Sitio([0; 128]);
    let mut m: libc::msghdr = std::mem::zeroed(); m.msg_iov = &mut v; m.msg_iovlen = 1; m.msg_control = c.0.as_mut_ptr().cast(); m.msg_controllen = c.0.len() as _;
    if libc::recvmsg(z, &mut m, libc::MSG_DONTWAIT | libc::MSG_CMSG_CLOEXEC) != 1 { return vec![] }
    let mut s = vec![]; let mut h = libc::CMSG_FIRSTHDR(&m);
    while !h.is_null() { if (*h).cmsg_level == libc::SOL_SOCKET && (*h).cmsg_type == libc::SCM_RIGHTS { let n = ((*h).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / 4; let p = libc::CMSG_DATA(h).cast::<RawFd>(); for i in 0..n { s.push(OwnedFd::from_raw_fd(p.add(i).read_unaligned())) } } h = libc::CMSG_NXTHDR(&m, h) }
    if s.len() != b[0] as usize { s.clear() } s
} }
#[cfg(test)] mod pruebas { use super::*; use std::{io::{Read, Write}, os::{fd::AsRawFd, unix::net::UnixStream}};
    #[test] fn van_y_vuelven() { let (a, b) = UnixStream::pair().unwrap(); let (mut r, w) = std::io::pipe().unwrap(); assert!(recoger(b.as_raw_fd()).is_empty()); assert!(mandar(a.as_raw_fd(), &[w.as_raw_fd(), a.as_raw_fd(), w.as_raw_fd()])); drop(w); let v = recoger(b.as_raw_fd()); assert_eq!(v.len(), 3); let mut v = v.into_iter(); std::fs::File::from(v.next().unwrap()).write_all(b"hola").unwrap(); drop(v); let mut t = String::new(); r.read_to_string(&mut t).unwrap(); assert_eq!(t, "hola"); }
}
