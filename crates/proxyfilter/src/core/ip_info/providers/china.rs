//! Province, city and carrier inside mainland China, which the worldwide
//! databases often give coarsely or only in English.
use super::{bounded, is_public, Attribution, IpAddr, MAX_BODY, REQUEST_TIMEOUT};
use serde::Deserialize;
use tokio::time::timeout;

pub(super) const NAME: &str = "opendata.baidu.com";
const URL: &str = "https://opendata.baidu.com/api.php?query={ip}&co=&resource_id=6006&oe=utf8";
/// Named as the source when this service supplied the detail.
pub(super) const WITH_DETAIL: &str = "ipwho.is + opendata.baidu.com";

/// What a `省市 运营商` line says.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ChinaPlace {
    pub(super) region: String,
    pub(super) city: Option<String>,
    pub(super) isp: Option<String>,
}

impl ChinaPlace {
    pub(super) fn apply(self, found: &mut Attribution) {
        found.country = Some("中国".into());
        found.region = Some(self.region);
        found.city = self.city;
        found.isp = self.isp.or(found.isp.take());
        found.provider = WITH_DETAIL;
    }
}

const PROVINCES: [&str; 31] = [
    "北京",
    "天津",
    "上海",
    "重庆",
    "河北",
    "山西",
    "辽宁",
    "吉林",
    "黑龙江",
    "江苏",
    "浙江",
    "安徽",
    "福建",
    "江西",
    "山东",
    "河南",
    "湖北",
    "湖南",
    "广东",
    "海南",
    "四川",
    "贵州",
    "云南",
    "陕西",
    "甘肃",
    "青海",
    "内蒙古",
    "广西",
    "西藏",
    "宁夏",
    "新疆",
];

/// Read `浙江省丽水市 电信`; anything that does not start with a province of
/// mainland China is left to the first service.
pub(super) fn parse_china(location: &str) -> Option<ChinaPlace> {
    let clean: String = location
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    let mut words = clean.split_whitespace();
    let place = words.next()?;
    let isp = words.next().map(str::to_owned);
    let place = place.strip_prefix("中国").unwrap_or(place);
    let province = PROVINCES.into_iter().find(|p| place.starts_with(p))?;
    let mut rest = &place[province.len()..];
    for suffix in [
        "省",
        "市",
        "壮族自治区",
        "回族自治区",
        "维吾尔自治区",
        "自治区",
    ] {
        if let Some(after) = rest.strip_prefix(suffix) {
            rest = after;
            break;
        }
    }
    let city = ["市", "自治州", "地区", "盟"]
        .into_iter()
        .filter_map(|end| rest.find(end))
        .min()
        .map_or(rest, |end| &rest[..end]);
    Some(ChinaPlace {
        region: province.to_owned(),
        city: (!city.is_empty()).then(|| city.to_owned()),
        isp,
    })
}

#[derive(Deserialize)]
struct ChinaPayload {
    #[serde(default)]
    data: Vec<ChinaEntry>,
}

#[derive(Deserialize)]
struct ChinaEntry {
    location: Option<String>,
}

pub(super) fn parse_china_body(body: &[u8]) -> Option<ChinaPlace> {
    let payload: ChinaPayload = serde_json::from_slice(body).ok()?;
    parse_china(payload.data.first()?.location.as_deref()?)
}

/// One more question for a mainland address. Without an answer the first
/// service's result stands.
pub(super) async fn china_detail(ip: IpAddr, client: &reqwest::Client) -> Option<ChinaPlace> {
    if !is_public(ip) {
        return None;
    }
    let url = URL.replace("{ip}", &ip.to_string());
    let response = timeout(REQUEST_TIMEOUT, client.get(&url).send())
        .await
        .ok()?
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    parse_china_body(&bounded(response, MAX_BODY).await?)
}
