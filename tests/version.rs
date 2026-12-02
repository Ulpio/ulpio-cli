use std::cmp::Ordering::*;
use ulpio::version::{compare, is_comparable};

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
