//! Each family has a separate HTTPS request inside a real upstream tunnel.
use super::*;
use http_body_util::{BodyExt, Empty};
use hyper::{body::Bytes, client::conn::http1, Request};
use hyper_util::rt::TokioIo;
use proxyfilter_engine::{mixed::route_tunnel, LoopGuard};
use tokio_rustls::{
    rustls::{pki_types::ServerName, ClientConfig, RootCertStore},
    TlsConnector,
};

fn tls() -> TlsConnector {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // Match the ring backend already built for reqwest on all desktop targets.
        #[expect(
            deprecated,
            reason = "rustls 0.23.49 flags ring's lack of post-quantum key exchange"
        )]
        let provider = tokio_rustls::rustls::crypto::ring::default_provider();
        let builder = ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .expect("ring supports the configured rustls protocol versions");
        Arc::new(builder.with_root_certificates(roots).with_no_client_auth())
    });
    TlsConnector::from(config.clone())
}

async fn through(
    route: &UpstreamRoute,
    host: &'static str,
    guard: &LoopGuard,
) -> Result<IpAddr, Problem> {
    let upstream = route_tunnel(route, host, guard)
        .await
        .map_err(|_| Problem::new(tr::err_node_tunnel, "PF7008"))?;
    let error = || Problem::new(tr::err_provider_response, "PF7004");
    let tls = tls()
        .connect(ServerName::try_from(host).map_err(|_| error())?, upstream)
        .await
        .map_err(|_| error())?;
    let (mut sender, connection) = http1::handshake(TokioIo::new(tls))
        .await
        .map_err(|_| error())?;
    let request = Request::get("/")
        .header("Host", host)
        .header("User-Agent", "ProxyFilterGUI")
        .header("Connection", "close")
        .body(Empty::<Bytes>::new())
        .map_err(|_| error())?;
    let read = async move {
        let response = sender.send_request(request).await.map_err(|_| error())?;
        if response.status().as_u16() == 429 {
            return Err(Problem::new(tr::err_no_provider, "PF7002"));
        }
        if !response.status().is_success() {
            return Err(error());
        }
        let mut body = response.into_body();
        let mut text = Vec::new();
        while let Some(frame) = body.frame().await {
            if let Ok(bytes) = frame.map_err(|_| error())?.into_data() {
                if text.len() + bytes.len() > MAX_INPUT {
                    return Err(error());
                }
                text.extend_from_slice(&bytes);
            }
        }
        providers::parse_echo(&text).ok_or_else(error)
    };
    // Cancellation drops both the HTTP driver and the tunnel.
    tokio::pin!(read);
    tokio::select! {biased; result=&mut read=>result, _=connection=>read.await}
}

async fn family(
    route: &UpstreamRoute,
    v4: bool,
    providers: &ProviderState,
    guard: &LoopGuard,
) -> Result<IpAddr, Problem> {
    let mut last = Problem::new(tr::err_no_provider, "PF7002");
    for url in if v4 { ECHO_V4 } else { ECHO_V6 } {
        if !providers.ready(url, Instant::now()) {
            continue;
        }
        let Some(host) = url.strip_prefix("https://") else {
            continue;
        };
        // Every hop adds its own handshake.
        let limit = REQUEST_TIMEOUT * (route.via.len() as u32 + 1);
        match timeout(limit, through(route, host, guard)).await {
            Ok(Ok(ip)) if ip.is_ipv4() == v4 => return Ok(ip),
            Ok(Err(err)) => {
                if err.code() == "PF7002" {
                    providers.cool_down(url);
                }
                last = err;
            }
            Ok(Ok(_)) => last = Problem::new(tr::err_node_no_exit, "PF7010"),
            Err(_) => last = Problem::new(tr::err_provider_timeout, "PF7003"),
        }
    }
    Err(last)
}

pub(super) fn combine(
    v4: Result<IpAddr, Problem>,
    v6: Result<IpAddr, Problem>,
) -> Result<NodeIps, Problem> {
    let (v4, v6) = match (v4, v6) {
        (Err(problem), Err(_)) => return Err(problem),
        (a, b) => (a.ok(), b.ok()),
    };
    let v4 = match v4 {
        Some(IpAddr::V4(ip)) => Some(ip),
        _ => None,
    };
    let v6 = match v6 {
        Some(IpAddr::V6(ip)) => Some(ip),
        _ => None,
    };
    if v4.is_none() && v6.is_none() {
        return Err(Problem::new(tr::err_node_no_exit, "PF7010"));
    }
    Ok(NodeIps {
        v4,
        v6,
        ..Default::default()
    })
}

/// The address the outside world sees at the end of `route`: one node, or a
/// whole chain. `None` is a chain with a hop that can't be used right now.
pub(super) async fn exit_through(
    route: Option<&UpstreamRoute>,
    providers: &ProviderState,
    guard: &LoopGuard,
) -> Result<NodeIps, Problem> {
    let Some(route) = route else {
        return Err(Problem::new(crate::i18n::runtime::chain_unusable, "PF1210"));
    };
    let mut hops = route.via.iter().chain(std::iter::once(&route.exit));
    if hops.any(|node| !node.protocol.supports_mixed_tcp() || node.auth_issue().is_some()) {
        return Err(Problem::new(tr::err_node_unsupported_plain, "PF7005"));
    }
    let (v4, v6) = tokio::join!(
        family(route, true, providers, guard),
        family(route, false, providers, guard)
    );
    combine(v4, v6)
}
