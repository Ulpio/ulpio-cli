use std::cmp::Ordering::*;
use ulpio::version::{compare, is_comparable, is_outdated};

#[test]
fn numeric_not_lexicographic() {
    assert_eq!(compare("1.10", "1.9"), Greater);
}

#[test]
fn trailing_zeros_ignored() {
    assert_eq!(compare("1.0.9271.0", "1.0.9271"), Equal);
}

#[test]
fn leading_v_ignored() {
    assert_eq!(compare("v2.56.1", "2.56.1"), Equal);
}

#[test]
fn suffix_is_prerelease() {
    assert_eq!(compare("1.25", "1.25b"), Greater);
    assert_eq!(compare("1.25b", "1.26b"), Less);
}

#[test]
fn suffix_case_insensitive() {
    assert_eq!(compare("2.56.1.Windows.1", "2.56.1.windows.1"), Equal);
}

#[test]
fn comparable() {
    assert!(is_comparable("v1.2"));
    assert!(!is_comparable("latest"));
    assert!(!is_comparable("Unknown"));
    assert!(!is_comparable(""));
}

#[test]
fn outdated_without_arp_versions_compares_with_latest() {
    assert_eq!(is_outdated("1.0", "1.1", &[]), Some(true));
    assert_eq!(is_outdated("1.1", "1.1", &[]), Some(false));
    assert_eq!(is_outdated("latest", "1.1", &[]), None);
    assert_eq!(is_outdated("1.0", "latest", &[]), None);
}

#[test]
fn outdated_uses_arp_versions_when_declared() {
    // Python: pacote 3.12.10, Apps e Recursos 3.12.10150.0.
    assert_eq!(is_outdated("3.12.7150.0", "3.12.10", &["3.12.10150.0"]), Some(true));
    assert_eq!(is_outdated("3.12.10150.0", "3.12.10", &["3.12.10150.0"]), Some(false));
    // JetBrains: pacote 2025.1, Apps e Recursos 251.100; o app já se atualizou para 251.200.
    assert_eq!(is_outdated("251.200", "2025.1", &["251.100"]), Some(false));
    // Variantes por arquitetura: só é antigo se for menor que todas.
    assert_eq!(is_outdated("26.6.0.357", "26.06", &["26.6.0.357", "26.6.0.1778"]), Some(false));
    // Versões de Apps e Recursos não comparáveis caem para a versão do pacote.
    assert_eq!(is_outdated("2026.1", "2026.2", &["2026.2 x64 (RELEASE)"]), Some(true));
}
