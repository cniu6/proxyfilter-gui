use super::*;
use crate::i18n::Locale;
use china::{china_detail, WITH_DETAIL};
mod china;
pub(crate) use crate::core::shared::{is_public, local_place};
#[cfg(test)]
mod tests;

/// Addresses that must never be sent to a third party.
pub(super) fn is_local(ip: IpAddr) -> bool {
    !is_public(ip)
}

#[derive(Deserialize)]
pub(super) struct GeoPayload {
    #[serde(default)]
    success: Option<bool>,
    #[serde(alias = "countryCode")]
    country_code: Option<String>,
    country: Option<String>,
    country_name: Option<String>,
    region: Option<String>,
    #[serde(alias = "regionName")]
    region_name: Option<String>,
    city: Option<String>,
    isp: Option<String>,
    org: Option<String>,
    asn: Option<serde_json::Value>,
    connection: Option<GeoConnection>,
}

#[derive(Deserialize)]
pub(super) struct GeoConnection {
    isp: Option<String>,
    asn: Option<serde_json::Value>,
}

impl GeoPayload {
    pub(super) fn attribution(self, provider: &'static str) -> Option<Attribution> {
        if self.success == Some(false) {
            return None;
        }
        let connection = self.connection.unwrap_or(GeoConnection {
            isp: None,
            asn: None,
        });
        if self.country_code.is_none()
            && self.country.is_none()
            && self.country_name.is_none()
            && self.city.is_none()
            && self.org.is_none()
            && connection.isp.is_none()
        {
            return None;
        }
        let clean = |v: Option<String>| {
            v.map(|s| s.chars().filter(|c| !c.is_control()).take(160).collect())
        };
        Some(Attribution {
            country_code: self.country_code.as_deref().and_then(CountryCode::parse),
            country: clean(self.country_name.or(self.country)),
            region: clean(self.region.or(self.region_name)),
            city: clean(self.city),
            isp: clean(self.isp.or(self.org).or(connection.isp)),
            asn: clean(self.asn.or(connection.asn).and_then(|v| match v {
                serde_json::Value::String(s) => Some(s),
                serde_json::Value::Number(n) if n.is_u64() => Some(format!("AS{n}")),
                _ => None,
            })),
            provider,
        })
    }
}

async fn bounded(mut response: reqwest::Response, limit: usize) -> Option<Vec<u8>> {
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if body.len() + chunk.len() > limit {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some(body)
}

pub(super) fn parse_echo(bytes: &[u8]) -> Option<IpAddr> {
    std::str::from_utf8(bytes)
        .ok()?
        .trim()
        .parse::<IpAddr>()
        .ok()
        .filter(|ip| is_public(*ip))
}

fn client() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("ProxyFilterGUI")
        .timeout(REQUEST_TIMEOUT)
}

/// The provider that only answers in English.
pub(super) const ENGLISH_ONLY: &str = GEO_PROVIDERS[0].0;
/// The language to ask for, out of those the services can answer in.
pub(super) fn language(locale: Locale) -> &'static str {
    match locale {
        Locale::Zh | Locale::ZhTw => "zh-CN",
        Locale::Ja => "ja",
        Locale::Es => "es",
        Locale::De => "de",
        Locale::Fr => "fr",
        Locale::Ru => "ru",
        Locale::PtBr => "pt-BR",
        _ => "en",
    }
}

/// The fixed provider name a kept answer came from.
pub(super) fn provider_name(kept: &str) -> &'static str {
    [GEO_PROVIDERS[0].0, GEO_PROVIDERS[1].0, WITH_DETAIL]
        .into_iter()
        .find(|name| *name == kept)
        .unwrap_or(GEO_PROVIDERS[1].0)
}

/// Query fixed HTTPS providers in order, each with an independent cooldown.
/// Only a validated address is appended; no cookies, credentials or local data
/// are added, and raw provider errors never reach the user. A language other
/// than English goes first to the service that answers in it.
pub(super) async fn lookup_attribution(
    ip: IpAddr,
    providers: Arc<ProviderState>,
    lang: &'static str,
) -> Result<Attribution, Problem> {
    let client = client()
        .build()
        .map_err(|_| Problem::new(tr::err_no_provider, "PF7002"))?;
    let [english, localized] = GEO_PROVIDERS;
    let url = format!("{}?lang={lang}", localized.1);
    let services = if lang == "en" {
        GEO_PROVIDERS
    } else {
        [(localized.0, url.as_str()), english]
    };
    let mut found = request_geo(ip, &providers, &client, &services).await?;
    let mainland = found.country_code.is_some_and(|c| c.as_str() == "CN");
    if lang == "zh-CN" && mainland && providers.ready(china::NAME, Instant::now()) {
        match china_detail(ip, &client).await {
            Some(detail) => detail.apply(&mut found),
            None => providers.cool_down(china::NAME),
        }
    }
    Ok(found)
}

async fn request_geo(
    ip: IpAddr,
    providers: &ProviderState,
    client: &reqwest::Client,
    services: &[(&'static str, &str)],
) -> Result<Attribution, Problem> {
    if !is_public(ip) {
        return Err(Problem::new(tr::err_invalid_ip, "PF7001"));
    }
    let address = ip.to_string();
    let mut first_failure = None;
    for (name, template) in services {
        if !providers.ready(name, Instant::now()) {
            continue;
        }
        let url = template.replace("{ip}", &address);
        let outcome = timeout(REQUEST_TIMEOUT, client.get(&url).send()).await;
        let response = match outcome {
            Ok(Ok(response)) if response.status().is_success() => response,
            Ok(Ok(_)) => {
                first_failure.get_or_insert(Problem::new(tr::err_provider_response, "PF7004"));
                providers.cool_down(name);
                continue;
            }
            _ => {
                first_failure.get_or_insert(Problem::new(tr::err_provider_timeout, "PF7003"));
                providers.cool_down(name);
                continue;
            }
        };
        let parsed = bounded(response, MAX_BODY)
            .await
            .and_then(|body| serde_json::from_slice::<GeoPayload>(&body).ok())
            .and_then(|payload| payload.attribution(name));
        match parsed {
            Some(attribution) => return Ok(attribution),
            None => {
                first_failure.get_or_insert(Problem::new(tr::err_provider_response, "PF7004"));
                providers.cool_down(name);
            }
        }
    }
    Err(first_failure.unwrap_or_else(|| Problem::new(tr::err_no_provider, "PF7002")))
}

/// Fetch this machine's public address from family-specific HTTPS echoes.
pub(super) async fn fetch_echo(
    urls: &[&'static str],
    v4: bool,
    providers: Arc<ProviderState>,
) -> Result<IpAddr, Problem> {
    let mut builder = client();
    // An unspecified local address of the matching family keeps the two checks
    // independent when the host has both stacks.
    builder = builder.local_address(if v4 {
        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    } else {
        IpAddr::V6(Ipv6Addr::UNSPECIFIED)
    });
    let client = builder
        .build()
        .map_err(|_| Problem::new(tr::err_no_provider, "PF7002"))?;
    let mut first_failure = None;
    for &url in urls {
        if !providers.ready(url, Instant::now()) {
            continue;
        }
        let outcome = timeout(REQUEST_TIMEOUT, client.get(url).send()).await;
        let response = match outcome {
            Ok(Ok(response)) if response.status().is_success() => response,
            Ok(Ok(response)) => {
                first_failure.get_or_insert(Problem::new(tr::err_provider_response, "PF7004"));
                if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
                    providers.cool_down(url);
                }
                continue;
            }
            _ => {
                first_failure.get_or_insert(Problem::new(tr::err_provider_timeout, "PF7003"));
                continue;
            }
        };
        let parsed = bounded(response, MAX_INPUT)
            .await
            .as_deref()
            .and_then(parse_echo);
        if let Some(ip) = parsed {
            if ip.is_ipv4() == v4 {
                return Ok(ip);
            }
        }
        first_failure.get_or_insert(Problem::new(tr::err_provider_response, "PF7004"));
    }
    Err(first_failure.unwrap_or_else(|| Problem::new(tr::err_no_provider, "PF7002")))
}
