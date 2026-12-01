use ulpio::catalog::mszip::{MszipError, decompress};

const RAW: &[u8] = include_bytes!("fixtures/discord.versionData.mszyml");
const EXPECTED: &[u8] = include_bytes!("fixtures/discord.versionData.yaml");

#[test]
fn decodes_real_version_data() {
    assert_eq!(decompress(RAW).unwrap(), EXPECTED);
}

#[test]
fn rejects_bad_magic() {
    assert!(matches!(decompress(&[0u8; 32]), Err(MszipError::BadMagic)));
}

#[test]
fn rejects_truncated_input() {
    assert!(matches!(
        decompress(&RAW[..RAW.len() / 2]),
        Err(MszipError::Truncated)
    ));
    // Cabeçalho só, com tamanho declarado diferente de zero.
    assert!(matches!(decompress(&RAW[..24]), Err(MszipError::SizeMismatch)));
    assert!(matches!(decompress(&RAW[..10]), Err(MszipError::Truncated)));
}
