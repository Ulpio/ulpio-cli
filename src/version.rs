//! Comparação de versões compatível com o winget.

use std::cmp::Ordering;

/// Parte da versão: (inteiro do prefixo numérico, resto em minúsculas).
fn parse_part(s: &str) -> (u128, String) {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (num, rest) = s.split_at(end);
    let n = if num.is_empty() { 0 } else { num.parse().unwrap_or(u128::MAX) };
    (n, rest.to_lowercase())
}

fn strip_v(v: &str) -> &str {
    let v = v.trim();
    v.strip_prefix(['v', 'V']).unwrap_or(v)
}

/// Compara duas versões: inteiros primeiro, depois o resto sem diferenciar
/// maiúsculas. Parte sem resto vale mais que parte com resto (`1.0` > `1.0b`).
/// Partes ausentes valem `(0, "")`.
pub fn compare(a: &str, b: &str) -> Ordering {
    let pa: Vec<_> = strip_v(a).split('.').map(parse_part).collect();
    let pb: Vec<_> = strip_v(b).split('.').map(parse_part).collect();
    let empty = (0, String::new());
    for i in 0..pa.len().max(pb.len()) {
        let (na, ra) = pa.get(i).unwrap_or(&empty);
        let (nb, rb) = pb.get(i).unwrap_or(&empty);
        let ord = na.cmp(nb).then_with(|| match (ra.is_empty(), rb.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => ra.cmp(rb),
        });
        if ord != Ordering::Equal {
            return ord;
        }
    }
    Ordering::Equal
}

/// `true` se, sem espaços e sem `v`/`V` inicial, a versão começa com dígito.
pub fn is_comparable(v: &str) -> bool {
    strip_v(v).chars().next().is_some_and(|c| c.is_ascii_digit())
}
