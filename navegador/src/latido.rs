//! El ritmo de la pantalla. La ventana avisa cada vez que cabe otro fotograma, y con ese aviso se mueve lo que se anima:
//! con un reloj propio, por muy parecido que fuera, cada cierto tiempo se perdería un fotograma y se vería un tirón.
use servo::RefreshDriver;
use std::{sync::{Arc, Condvar, Mutex}, time::{Duration, Instant}};

type Aviso = Box<dyn Fn() + Send + 'static>;
struct Dentro { esperan: Vec<Aviso>, hasta: Option<Instant>, ultimo: Option<Instant>, periodo: Duration }
#[derive(Clone)] pub struct Latido(Arc<(Mutex<Dentro>, Condvar)>);
impl Latido {
    pub fn nuevo() -> Self {
        let l = Self(Arc::new((Mutex::new(Dentro { esperan: vec![], hasta: None, ultimo: None, periodo: Duration::from_micros(16_667) }), Condvar::new()))); let x = l.clone();
        // Si no llega ningún aviso, porque no se ha mandado nada nuevo a la pantalla, el tiempo sigue pasando igual.
        std::thread::Builder::new().name("latido".into()).spawn(move || { let (m, c) = &*x.0; let mut d = m.lock().unwrap(); loop {
            match d.hasta { None => d = c.wait(d).unwrap(), Some(t) => { let falta = t.saturating_duration_since(Instant::now()); if falta.is_zero() { d.hasta = None; let v = std::mem::take(&mut d.esperan); drop(d); for f in v { f() } d = m.lock().unwrap() } else { d = c.wait_timeout(d, falta).unwrap().0 } } }
        } }).expect("sin hilos"); l
    }
    /// La pantalla está lista para otro fotograma.
    pub fn pulso(&self) {
        let v = { let mut d = self.0.0.lock().unwrap(); let t = Instant::now(); if let Some(a) = d.ultimo.replace(t) { let p = t - a; if p > Duration::from_millis(2) && p < Duration::from_millis(45) { d.periodo = (d.periodo * 7 + p) / 8 } } d.hasta = None; std::mem::take(&mut d.esperan) };
        for f in v { f() }
    }
}
impl RefreshDriver for Latido {
    fn observe_next_frame(&self, f: Aviso) { let mut d = self.0.0.lock().unwrap(); d.esperan.push(f); if d.hasta.is_none() { let p = d.periodo; d.hasta = Some(Instant::now() + p + p / 4); self.0.1.notify_one() } }
}
#[cfg(test)] mod pruebas { use super::*; use std::sync::mpsc::channel;
    #[test] fn con_aviso_y_sin_el() { let l = Latido::nuevo(); let (t, r) = channel(); let u = t.clone(); let a = Instant::now(); l.observe_next_frame(Box::new(move || { let _ = t.send(1); })); r.recv_timeout(Duration::from_secs(2)).unwrap(); assert!(a.elapsed() > Duration::from_millis(15)); let a = Instant::now(); l.observe_next_frame(Box::new(move || { let _ = u.send(2); })); l.pulso(); assert_eq!(r.recv_timeout(Duration::from_secs(2)), Ok(2)); assert!(a.elapsed() < Duration::from_millis(15)); }
}
