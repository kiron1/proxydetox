mod environment;

use std::io::Read;

use crate::environment::Environment;
use bytes::Buf;
use http::{
    Request,
    header::{CONTENT_TYPE, HOST},
};
use http_body_util::BodyExt;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn api_get_request() {
    let env = Environment::new().await;

    let req = Request::get("/").body(crate::environment::empty()).unwrap();

    let resp = env.send(req).await;

    assert_eq!(resp.status(), http::StatusCode::OK);

    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn api_invalid_request() {
    let env = Environment::new().await;

    let req = Request::options(env.proxy_uri().path_and_query("/").build().unwrap())
        .body(crate::environment::empty())
        .unwrap();

    let resp = env.send(req).await;

    assert_ne!(resp.status(), http::StatusCode::OK);

    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn api_get_proxy_pac() {
    let env = Environment::new().await;

    let req = Request::get("/proxy.pac")
        .header(HOST, env.proxy_addr().to_string())
        .body(crate::environment::empty())
        .unwrap();

    let resp = env.send(req).await;

    assert_eq!(resp.status(), http::StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("application/x-ns-proxy-autoconfig")
    );
    let body = resp
        .into_body()
        .collect()
        .await
        .expect("receive body")
        .aggregate();
    let mut data = Vec::new();
    body.reader().read_to_end(&mut data).expect("read_to_end");
    let body = String::from_utf8(data).expect("UTF-8 data");
    assert_eq!(
        body,
        format!(
            "function FindProxyForURL(url, host) {{ return \"PROXY {}\"; }}\n",
            env.proxy_uri()
                .path_and_query("/")
                .build()
                .unwrap()
                .authority()
                .unwrap()
        )
    );

    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn api_after_client_reset() {
    crate::environment::init_crypto_provider();

    let listener = tokio::net::TcpListener::bind(std::net::SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();

    // Queue a connection that is reset before the server accepts it.
    let reset = tokio::net::TcpStream::connect(addr).await.unwrap();
    reset.set_zero_linger().unwrap();
    drop(reset);

    let context = proxydetoxlib::Context::builder()
        .pac_script(proxydetoxlib::DEFAULT_PAC_SCRIPT.to_string())
        .build();
    let (server, control) = proxydetoxlib::server::Server::new(
        tokio_stream::wrappers::TcpListenerStream::new(listener),
        context,
    );
    let server = tokio::spawn(async move { server.run().await });

    let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .unwrap();
    tokio::spawn(connection);
    let req = Request::get("/")
        .header(http::header::CONNECTION, "close")
        .body(crate::environment::empty())
        .unwrap();
    let resp = sender.send_request(req).await.unwrap();
    assert_eq!(resp.status(), http::StatusCode::OK);

    control.shutdown();
    server.await.unwrap().unwrap();
}
