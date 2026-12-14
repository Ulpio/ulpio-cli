//! Decodificador do contêiner MSZIP (Windows Compression API) usado pelos
//! `versionData.mszyml` do catálogo do winget.
//!
//! Formato: cabeçalho de 24 bytes (magic u32 LE em 0, tamanho descomprimido
//! u64 LE em 8) seguido de blocos `[u32 LE tamanho][bytes]`. Cada bloco começa
//! com "CK" e continua com deflate cru; do segundo bloco em diante, os últimos
//! 32 KiB do bloco anterior descomprimido servem de dicionário.

use flate2::{Decompress, FlushDecompress, Status};

const MAGIC: u32 = 0xC0E5_510A;
const HEADER_LEN: usize = 24;
const WINDOW: usize = 32 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum MszipError {
    #[error("{}", crate::ts!("assinatura MSZIP inválida", "invalid MSZIP signature"))]
    BadMagic,
    #[error("{}", crate::ts!("bloco MSZIP inválido", "invalid MSZIP block"))]
    BadBlock,
    #[error("{}", crate::ts!("dados MSZIP truncados", "truncated MSZIP data"))]
    Truncated,
    #[error("{}", crate::ts!("tamanho descomprimido não confere com o cabeçalho", "the uncompressed size does not match the header"))]
    SizeMismatch,
}

pub fn decompress(data: &[u8]) -> Result<Vec<u8>, MszipError> {
    if data.len() < HEADER_LEN {
        return Err(MszipError::Truncated);
    }
    let magic = u32::from_le_bytes(data[0..4].try_into().unwrap());
    if magic != MAGIC {
        return Err(MszipError::BadMagic);
    }
    let declared = u64::from_le_bytes(data[8..16].try_into().unwrap());

    let mut out: Vec<u8> = Vec::new();
    let mut prev_start = 0usize;
    let mut off = HEADER_LEN;
    while off < data.len() {
        let size_bytes = data.get(off..off + 4).ok_or(MszipError::Truncated)?;
        let size = u32::from_le_bytes(size_bytes.try_into().unwrap()) as usize;
        off += 4;
        let end = off.checked_add(size).ok_or(MszipError::Truncated)?;
        let block = data.get(off..end).ok_or(MszipError::Truncated)?;
        off = end;
        let body = block.strip_prefix(b"CK").ok_or(MszipError::BadBlock)?;

        let mut inflater = Decompress::new(false);
        if prev_start < out.len() {
            let prev = &out[prev_start..];
            inflater
                .set_dictionary(&prev[prev.len().saturating_sub(WINDOW)..])
                .map_err(|_| MszipError::BadBlock)?;
        }
        prev_start = out.len();
        inflate_block(&mut inflater, body, &mut out)?;
    }

    if out.len() as u64 != declared {
        return Err(MszipError::SizeMismatch);
    }
    Ok(out)
}

fn inflate_block(inflater: &mut Decompress, body: &[u8], out: &mut Vec<u8>) -> Result<(), MszipError> {
    loop {
        if out.capacity() - out.len() < 4096 {
            out.reserve(WINDOW);
        }
        let in_before = inflater.total_in();
        let out_before = inflater.total_out();
        let consumed = in_before as usize;
        let status = inflater
            .decompress_vec(&body[consumed..], out, FlushDecompress::Finish)
            .map_err(|_| MszipError::BadBlock)?;
        match status {
            Status::StreamEnd => return Ok(()),
            Status::Ok | Status::BufError => {
                if inflater.total_in() == in_before && inflater.total_out() == out_before {
                    // Sem progresso mesmo com espaço de saída: entrada acabou antes do fim.
                    return Err(MszipError::BadBlock);
                }
            }
        }
    }
}
