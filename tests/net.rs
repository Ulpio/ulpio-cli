//! Novas tentativas dos GETs e o texto dos erros de rede.

use ulpio::net::get_bytes;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn transient_failure_is_retried() {
    let srv = MockServer::start().await;
    Mock::given(method("GET")).and(path("/a")).respond_with(ResponseTemplate::new(503)).up_to_n_times(1).expect(1).mount(&srv).await;
    Mock::given(method("GET")).and(path("/a")).respond_with(ResponseTemplate::new(200).set_body_string("ok")).expect(1).mount(&srv).await;
    let body = get_bytes(&reqwest::Client::new(), &format!("{}/a", srv.uri())).await.unwrap();
    assert_eq!(body, b"ok");
}

#[tokio::test]
async fn definitive_failure_is_not_retried() {
    let srv = MockServer::start().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(404)).expect(1).mount(&srv).await;
    let e = get_bytes(&reqwest::Client::new(), &format!("{}/a", srv.uri())).await.unwrap_err().to_string();
    assert!(e.contains("HTTP 404"), "{e}");
}

#[tokio::test]
async fn no_connection_says_so_in_one_sentence() {
    // Porta reservada e liberada: ninguém escuta nela.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let e = get_bytes(&reqwest::Client::new(), &format!("http://127.0.0.1:{port}/a")).await.unwrap_err();
    let e = format!("{e:#}");
    assert!(e.starts_with("sem conexão com 127.0.0.1; confira a internet ("), "{e}");
    assert!(!e.contains("error sending request"), "{e}");
}
