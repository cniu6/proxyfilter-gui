//! A flag and a place beside an address, and the hover panel whose text can be
//! selected and copied.
use crate::core::ip_info::{short_name, Attribution, Carrier, CountryCode, Place};
use crate::i18n::ip_info as tr;
use crate::ui::tokens::BODY;
use gpui_kit::component::{h_flex, label::Label, theme::ActiveTheme, tooltip::Tooltip, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

/// The text under an address: the size of a table's second line.
pub(in crate::ui) const PLACE_TEXT: Pixels = px(11.);
/// Width the flag and its gap take beside the text.
pub(in crate::ui) const FLAG_ROOM: f32 = 17.;

/// One flag per line, `CC <svg>`; see `resources/flags/LICENSE`.
const FLAGS: &str = include_str!("../../../resources/flags/flags.txt");
/// ISO 3166-1 alpha-2 region names generated from Unicode CLDR (`Locale::ALL` order).
const COUNTRIES: &str = include_str!("../../../resources/countries/countries.txt");

/// Localized country or region name for the active UI language.
pub(in crate::ui) fn country_name(code: CountryCode) -> Option<&'static str> {
    static TABLE: LazyLock<HashMap<String, [&'static str; 14]>> = LazyLock::new(|| {
        let mut map = HashMap::new();
        for line in COUNTRIES.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut cols = line.split('\t');
            let Some(code) = cols.next() else {
                continue;
            };
            let mut names = [""; 14];
            let mut count = 0;
            for slot in &mut names {
                if let Some(name) = cols.next() {
                    *slot = name;
                    count += 1;
                }
            }
            if count == 14 {
                map.insert(code.to_owned(), names);
            }
        }
        map
    });
    let index = crate::i18n::current() as usize;
    TABLE
        .get(code.as_str())
        .and_then(|names| names.get(index).copied())
        .filter(|name| !name.is_empty())
}

/// Prefer the active locale's country name over the raw string returned by an API.
pub(in crate::ui) fn country_value(a: &Attribution) -> Option<String> {
    let raw = a
        .country_code
        .and_then(country_name)
        .or(a.country.as_deref())?;
    let name = short_name(raw);
    (!name.is_empty()).then(|| name.to_owned())
}

fn flag_source(code: CountryCode) -> Option<String> {
    let svg = FLAGS
        .lines()
        .find_map(|line| line.strip_prefix(code.as_str())?.strip_prefix(' '))?;
    // A small intrinsic size, so each flag is not rastered at full size.
    Some(svg.replacen("<svg ", r#"<svg width="30" height="20" "#, 1))
}

/// Windows has no flag emoji, so the flags are pictures.
pub(in crate::ui) fn flag(code: CountryCode) -> Option<Div> {
    static DECODED: LazyLock<Mutex<HashMap<String, Option<Arc<Image>>>>> =
        LazyLock::new(Default::default);
    let image = DECODED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(code.as_str().to_owned())
        .or_insert_with(|| {
            flag_source(code)
                .map(|svg| Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))
        })
        .clone()?;
    Some(
        div()
            .flex_shrink_0()
            .w(px(14.))
            .h(px(10.))
            .child(img(image).w(px(14.)).h(px(10.))),
    )
}

/// The large Chinese carriers by the name people use for them.
pub(in crate::ui) fn carrier(isp: &str) -> String {
    match Carrier::of(isp) {
        Some(Carrier::Telecom) => tr::isp_telecom().into(),
        Some(Carrier::Unicom) => tr::isp_unicom().into(),
        Some(Carrier::Mobile) => tr::isp_mobile().into(),
        Some(Carrier::Broadnet) => tr::isp_broadnet().into(),
        Some(Carrier::Cernet) => tr::isp_cernet().into(),
        None => isp.to_owned(),
    }
}

/// Country, region and city in display order, without repeating adjacent names.
pub(in crate::ui) fn region_parts(a: &Attribution) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(country) = country_value(a) {
        parts.push(country);
    }
    for name in [&a.region, &a.city].into_iter().flatten() {
        let name = short_name(name);
        if !name.is_empty() && parts.last().is_none_or(|last| last != name) {
            parts.push(name.to_owned());
        }
    }
    parts
}

/// Country, region, city and carrier, without repeating a name.
fn whole(a: &Attribution) -> String {
    let mut parts = region_parts(a);
    if let Some(isp) = a.isp.as_deref().filter(|isp| !isp.is_empty()) {
        parts.push(carrier(isp));
    }
    if parts.is_empty() {
        return a.country_code.map_or_else(
            || tr::result_unknown().into(),
            |c| country_name(c).unwrap_or_else(|| c.as_str()).to_owned(),
        );
    }
    parts.join(" ")
}

pub(in crate::ui) fn text(place: &Place) -> String {
    match place {
        Place::Loopback => tr::place_loopback().into(),
        Place::Lan => tr::place_lan().into(),
        Place::Reserved => tr::place_reserved().into(),
        Place::Pending => tr::place_pending().into(),
        Place::Failed => tr::place_failed().into(),
        Place::Known(a) => whole(a),
    }
}

/// The flag, if the place has one, and the place on one truncated line.
pub(in crate::ui) fn line(place: &Place, cx: &App) -> Div {
    let flag_of = match place {
        Place::Known(a) => a.country_code.and_then(flag),
        _ => None,
    };
    h_flex()
        .min_w_0()
        .items_center()
        .gap(px(3.))
        .text_size(PLACE_TEXT)
        .line_height(px(13.))
        .text_color(cx.theme().muted_foreground)
        .children(flag_of)
        .child(div().min_w_0().truncate().child(text(place)))
}

/// One address in the hover panel.
#[derive(Clone)]
pub(in crate::ui) struct TipRow {
    pub(in crate::ui) family: &'static str,
    pub(in crate::ui) address: String,
    pub(in crate::ui) place: Option<Place>,
}

/// A hover panel the pointer can move into: every address and place in it can
/// be selected and copied. It occludes the row underneath, so a drag in it
/// selects text; the press must go on to the window's selection layer.
pub(in crate::ui) fn tip(
    title: SharedString,
    rows: Vec<TipRow>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    Tooltip::element(move |_, cx| {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .id("address-tip")
            .occlude()
            .cursor_text()
            .gap_1()
            .max_w(px(440.))
            .text_size(BODY)
            .child(div().text_color(muted).child(title.clone()))
            .children(rows.iter().enumerate().map(|(ix, row)| {
                let place = row.place.as_ref();
                v_flex()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .when(!row.family.is_empty(), |line| {
                                line.child(div().text_color(muted).child(row.family))
                            })
                            .child(
                                div()
                                    .id(("address", ix))
                                    .child(Label::new(row.address.clone()).selectable(true)),
                            ),
                    )
                    .when_some(place, |block, place| {
                        let flag_of = match place {
                            Place::Known(a) => a.country_code.and_then(flag),
                            _ => None,
                        };
                        block.child(
                            h_flex().gap_1().items_center().children(flag_of).child(
                                div()
                                    .id(("place", ix))
                                    .child(Label::new(text(place)).selectable(true)),
                            ),
                        )
                    })
            }))
    })
    .build(window, cx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn found(code: &str, country: &str, region: &str, city: &str, isp: &str) -> Place {
        Place::Known(Attribution {
            country_code: CountryCode::parse(code),
            country: Some(country.into()),
            region: Some(region.into()),
            city: Some(city.into()),
            isp: Some(isp.into()),
            asn: None,
            provider: "ipwho.is",
        })
    }

    #[test]
    fn a_place_reads_as_country_province_city_carrier() {
        assert_eq!(
            text(&found("cn", "中国", "浙江省", "丽水市", "Chinanet")),
            "中国 浙江 丽水 电信"
        );
        assert_eq!(
            text(&found(
                "cn",
                "中国",
                "北京市",
                "北京",
                "China Unicom Beijing"
            )),
            "中国 北京 联通"
        );
        assert_eq!(
            text(&found(
                "us",
                "美国",
                "California",
                "Los Angeles",
                "Example Hosting"
            )),
            "美国 California Los Angeles Example Hosting"
        );
    }

    #[test]
    fn country_names_adapt_to_every_locale() {
        use crate::i18n::{with_locale, Locale};
        let cn = CountryCode::parse("CN").unwrap();
        let us = CountryCode::parse("US").unwrap();
        let jp = CountryCode::parse("JP").unwrap();
        let tw = CountryCode::parse("TW").unwrap();
        for locale in Locale::ALL {
            with_locale(locale, || {
                for code in [cn, us, jp, tw] {
                    assert!(
                        country_name(code).is_some(),
                        "missing {code:?} for {locale:?}"
                    );
                }
            });
        }
        let sample = found("CN", "中国", "浙江省", "丽水市", "Chinanet");
        with_locale(Locale::En, || {
            let line = text(&sample);
            assert!(line.starts_with("China "), "{line}");
            assert!(line.ends_with("China Telecom"), "{line}");
        });
        with_locale(Locale::ZhTw, || {
            let line = text(&sample);
            assert!(line.starts_with("中國 "), "{line}");
            assert!(line.ends_with("電信"), "{line}");
        });
        with_locale(Locale::Ko, || {
            assert!(text(&sample).starts_with("중국 "));
        });
        with_locale(Locale::Ru, || {
            assert!(text(&sample).starts_with("Китай "));
        });
        with_locale(Locale::Ar, || {
            assert!(text(&sample).starts_with("الصين "));
        });
        with_locale(Locale::He, || {
            assert!(text(&sample).starts_with("סין "));
        });
    }

    #[test]
    fn every_looked_up_country_code_has_a_flag() {
        for code in ["CN", "US", "HK", "TW", "JP", "SG", "DE", "GB"] {
            let svg = flag_source(CountryCode::parse(code).unwrap()).unwrap();
            assert!(svg.starts_with(r#"<svg width="30" height="20" "#), "{code}");
        }
        assert!(flag_source(CountryCode::parse("ZZ").unwrap()).is_none());
    }
}
