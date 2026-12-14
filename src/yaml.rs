//! Leitura dos YAML do catálogo e das taps.

use anyhow::Result;
use serde::de::DeserializeOwned;
use serde_saphyr::options::{DuplicateKeyPolicy, MergeKeyPolicy};

/// Lê um documento. As opções seguem o YAML 1.2, como nos manifests do winget: `no` e `1_000` são
/// texto, e um número com zeros à esquerda (uma versão `0755`) não perde os zeros.
pub fn from_str<T: DeserializeOwned>(yaml: &str) -> Result<T> {
    let options = serde_saphyr::options! {
        duplicate_keys: DuplicateKeyPolicy::PassThrough,
        merge_keys: MergeKeyPolicy::AsOrdinary,
        ignore_binary_tag_for_string: true,
        leading_zero_numbers_as_strings: true,
        allow_numeric_underscores: false,
        lowercase_radix_prefixes_only: true,
        strict_booleans: true,
        null_as_string: true,
        with_snippet: false,
    };
    Ok(serde_saphyr::from_str_with_options(yaml, options)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    struct Doc {
        v: String,
        #[serde(default)]
        ok: Option<bool>,
    }

    #[test]
    fn versions_keep_their_text() {
        for v in ["1.0", "1.10", "0755", "007", "1_000", "0x1F", "1e5", "no", "true", "2024-01-02", "12:30:45"] {
            assert_eq!(from_str::<Doc>(&format!("v: {v}\n")).unwrap().v, v);
        }
        assert_eq!(from_str::<Doc>("v: '1.10' # x\n").unwrap().v, "1.10");
    }

    #[test]
    fn byte_order_mark_is_accepted() {
        assert_eq!(from_str::<Doc>("\u{feff}v: a\n").unwrap().v, "a");
    }

    #[test]
    fn only_true_and_false_are_booleans() {
        assert_eq!(from_str::<Doc>("v: a\nok: true\n").unwrap().ok, Some(true));
        assert!(from_str::<Doc>("v: a\nok: yes\n").is_err());
    }

    #[test]
    fn errors_fit_one_line_and_say_where() {
        for yaml in ["v: a\nok: x\n", "v: a\n}}\n", "v: *nada\n", "v: a\nv: b\n", ""] {
            let e = format!("{:#}", from_str::<Doc>(yaml).unwrap_err());
            assert!(!e.trim().contains('\n'), "{e}");
        }
        let e = format!("{:#}", from_str::<Doc>("v: a\nok: x\n").unwrap_err());
        assert!(e.contains("line 2"), "{e}");
    }

    /// Um YAML pequeno que se expande em 10^10 itens (uma tap maliciosa) é recusado, não trava.
    #[test]
    fn alias_bomb_and_deep_nesting_are_rejected() {
        let mut bomb = String::from("v: a\nz0: &a0 [x,x,x,x,x,x,x,x,x,x]\n");
        for i in 1..10 {
            let refs = vec![format!("*a{}", i - 1); 10].join(",");
            bomb.push_str(&format!("z{i}: &a{i} [{refs}]\n"));
        }
        assert!(from_str::<serde_json::Value>(&bomb).is_err());
        let deep = format!("v: a\nz: {}{}\n", "[".repeat(100_000), "]".repeat(100_000));
        assert!(from_str::<Doc>(&deep).is_err());
    }
}
