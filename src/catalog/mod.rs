pub mod index;
pub mod manifest;
pub mod mszip;

/// URL base padrão do cache CDN do winget.
pub const DEFAULT_CDN: &str = "https://cdn.winget.microsoft.com/cache";

/// De onde o catálogo é baixado. Os testes passam a URL do servidor simulado diretamente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogSource {
    pub base_url: String,
}

impl Default for CatalogSource {
    fn default() -> Self {
        CatalogSource { base_url: DEFAULT_CDN.to_string() }
    }
}

impl CatalogSource {
    /// Lê `ULPIO_CDN`; senão usa o padrão. Usado apenas pelo `main`.
    pub fn from_env() -> Self {
        match std::env::var("ULPIO_CDN") {
            Ok(v) if !v.trim().is_empty() => CatalogSource { base_url: v.trim_end_matches('/').to_string() },
            _ => CatalogSource::default(),
        }
    }
}
