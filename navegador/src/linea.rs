//! El idioma entre la ventana y el motor: una orden por línea, con los campos separados por tabuladores.
/// Junta los campos de una orden en una línea, con el salto al final.
pub fn unir(c: &[&str]) -> String {
    let mut s = String::new();
    for (i, x) in c.iter().enumerate() {
        if i > 0 { s.push('\t') }
        for l in x.chars() { match l { '\\' => s.push_str("\\\\"), '\t' => s.push_str("\\t"), '\n' => s.push_str("\\n"), '\r' => s.push_str("\\r"), l => s.push(l) } }
    }
    s.push('\n'); s
}
/// Los campos de una línea.
pub fn partir(l: &str) -> Vec<String> {
    l.trim_end_matches('\n').split('\t').map(|x| {
        let (mut s, mut i) = (String::with_capacity(x.len()), x.chars());
        while let Some(l) = i.next() { if l != '\\' { s.push(l); continue } match i.next() { Some('t') => s.push('\t'), Some('n') => s.push('\n'), Some('r') => s.push('\r'), Some(o) => s.push(o), None => {} } }
        s
    }).collect()
}
#[test] fn ida_y_vuelta() { let v = ["a", "", "b\tc\n\\d", "ñ\r"]; assert_eq!(partir(&unir(&v)), v); assert_eq!(unir(&v).matches('\n').count(), 1) }
