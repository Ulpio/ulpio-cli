//! GETs com novas tentativas: uma falha de rede de um instante (DNS, conexão derrubada, HTTP 5xx)
//! não derruba o comando. Um erro definitivo (404, certificado) volta na hora.

use crate::tr;
use std::future::Future;
use std::time::Duration;

use anyhow::anyhow;
use reqwest::StatusCode;

/// Espera antes de cada nova tentativa.
pub const RETRY_DELAYS: [Duration; 2] = [Duration::from_millis(500), Duration::from_secs(2)];

/// Vale tentar de novo com este status?
pub fn transient_status(s: StatusCode) -> bool {
    s.is_server_error() || s == StatusCode::REQUEST_TIMEOUT || s == StatusCode::TOO_MANY_REQUESTS
}

/// Vale tentar de novo depois deste erro?
pub fn transient(e: &reqwest::Error) -> bool {
    match e.status() {
        Some(s) => transient_status(s),
        // `is_decode` inclui a conexão cortada no meio do corpo: aqui ninguém decodifica JSON.
        None => !(e.is_builder() || e.is_redirect()),
    }
}

/// Repete `op` enquanto o erro for passageiro, com as esperas de [`RETRY_DELAYS`].
pub async fn retry<T, F, Fut>(mut op: F) -> reqwest::Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = reqwest::Result<T>>,
{
    for delay in RETRY_DELAYS {
        match op().await {
            Err(e) if transient(&e) => tokio::time::sleep(delay).await,
            r => return r,
        }
    }
    op().await
}

/// GET do corpo inteiro, com novas tentativas.
pub async fn get_bytes(client: &reqwest::Client, url: &str) -> anyhow::Result<Vec<u8>> {
    retry(|| async { client.get(url).send().await?.error_for_status()?.bytes().await })
        .await
        .map(|b| b.to_vec())
        .map_err(|e| explain(&e, url))
}

/// Como [`get_bytes`], recusando um corpo maior que `max`.
pub async fn get_bytes_up_to(client: &reqwest::Client, url: &str, max: usize) -> anyhow::Result<Vec<u8>> {
    let body = retry(|| async {
        let mut r = client.get(url).send().await?.error_for_status()?;
        let mut body = Vec::new();
        while let Some(chunk) = r.chunk().await? {
            body.extend_from_slice(&chunk);
            if body.len() > max {
                break;
            }
        }
        Ok(body)
    })
    .await
    .map_err(|e| explain(&e, url))?;
    if body.len() > max {
        return Err(anyhow!(tr!("{url} é maior que {} MB", "{url} is larger than {} MB", max / (1024 * 1024))));
    }
    Ok(body)
}

/// Erro de rede em uma frase: o host e a causa mais funda, sem a cadeia do reqwest.
pub fn explain(e: &reqwest::Error, url: &str) -> anyhow::Error {
    if let Some(s) = e.status() {
        return anyhow!(tr!("{url} respondeu HTTP {}", "{url} answered HTTP {}", s.as_u16()));
    }
    let host = reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| url.into());
    let mut cause: &dyn std::error::Error = e;
    while let Some(s) = cause.source() {
        cause = s;
    }
    if e.is_connect() {
        anyhow!(tr!("sem conexão com {host}; confira a internet ({cause})", "no connection to {host}; check your internet ({cause})"))
    } else if e.is_timeout() {
        anyhow!(tr!("{host} demorou demais para responder", "{host} took too long to answer"))
    } else {
        anyhow!(tr!("falha ao baixar {url}: {cause}", "could not download {url}: {cause}"))
    }
}
