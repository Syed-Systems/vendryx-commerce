//! The five filters available to storefront templates.

use chrono::{DateTime, Utc};
use minijinja::value::Serde;
use minijinja::{Environment, Error, ErrorKind};
use rust_decimal::{Decimal, RoundingStrategy};
use std::collections::HashMap;
use std::sync::Arc;

use crate::themes::ThemeRegistry;

/// Registers the storefront's documented template filters.
pub fn register(
    environment: &mut Environment<'_>,
    registry: Arc<ThemeRegistry>,
    theme_id: &str,
    translations: HashMap<String, String>,
) {
    environment.add_filter("money", money);
    environment.add_filter("image_url", image_url);

    let theme_id = theme_id.to_owned();
    environment.add_filter("asset_url", move |path: String| -> Result<String, Error> {
        let theme = registry
            .get(&theme_id)
            .ok_or_else(|| Error::new(ErrorKind::InvalidOperation, "active theme is not loaded"))?;
        theme
            .asset_url(&path)
            .ok_or_else(|| Error::new(ErrorKind::InvalidOperation, "theme asset was not found"))
    });

    environment.add_filter("t", move |key: String| {
        if let Some(value) = translations.get(&key) {
            value.clone()
        } else {
            tracing::warn!(translation_key = %key, "missing storefront translation");
            key
        }
    });

    environment.add_filter("date", date);
}

fn money(amount: Serde<Decimal>, currency_code: String) -> String {
    format_money(*amount, &currency_code)
}

fn format_money(amount: Decimal, currency_code: &str) -> String {
    let currency = currency_code.trim().to_ascii_uppercase();
    let decimal_places = if currency == "BDT" { 0 } else { 2 };
    let rounded =
        amount.round_dp_with_strategy(decimal_places, RoundingStrategy::MidpointAwayFromZero);
    let raw = format!("{:.*}", decimal_places as usize, rounded);
    let (integer, fractional) = raw
        .split_once('.')
        .map_or((raw.as_str(), None), |(whole, fraction)| {
            (whole, Some(fraction))
        });
    let negative = integer.starts_with('-');
    let digits = integer.strip_prefix('-').unwrap_or(integer);
    let grouped = group_digits(digits);
    let integer = if negative {
        format!("-{grouped}")
    } else {
        grouped
    };
    let value = match fractional {
        Some(fraction) => format!("{integer}.{fraction}"),
        None => integer,
    };

    match currency.as_str() {
        "USD" => format!("${value}"),
        "EUR" => format!("\u{20AC}{value}"),
        "GBP" => format!("\u{00A3}{value}"),
        "BDT" => format!("\u{09F3}{value}"),
        _ => format!("{value} {currency}"),
    }
}

fn group_digits(digits: &str) -> String {
    let mut reversed = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.bytes().rev().enumerate() {
        if index > 0 && index % 3 == 0 {
            reversed.push(',');
        }
        reversed.push(char::from(digit));
    }
    reversed.chars().rev().collect()
}

fn image_url(url: String, requested_width: i64) -> String {
    let width = [160_i64, 320, 640, 960, 1280]
        .into_iter()
        .find(|candidate| *candidate >= requested_width)
        .unwrap_or(1280);
    let (base, fragment) = url
        .split_once('#')
        .map_or((url.as_str(), None), |(base, fragment)| {
            (base, Some(fragment))
        });
    let separator = if base.contains('?') { '&' } else { '?' };
    match fragment {
        Some(fragment) => format!("{base}{separator}w={width}#{fragment}"),
        None => format!("{base}{separator}w={width}"),
    }
}

fn date(value: Serde<DateTime<Utc>>, format: String) -> Result<String, Error> {
    match format.as_str() {
        "short" => Ok(value.format("%-d %b %Y").to_string()),
        "long" => Ok(value.format("%-d %B %Y").to_string()),
        _ => Err(Error::new(
            ErrorKind::InvalidOperation,
            "date format must be short or long",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use minijinja::context;

    #[test]
    fn image_width_uses_the_nearest_larger_size_and_keeps_query_and_fragment() {
        assert_eq!(
            image_url("https://cdn.example/item.jpg".to_owned(), 161),
            "https://cdn.example/item.jpg?w=320"
        );
        assert_eq!(
            image_url(
                "https://cdn.example/item.jpg?fit=crop#hero".to_owned(),
                1280
            ),
            "https://cdn.example/item.jpg?fit=crop&w=1280#hero"
        );
        assert_eq!(
            image_url("https://cdn.example/item.jpg".to_owned(), 2400),
            "https://cdn.example/item.jpg?w=1280"
        );
    }

    #[test]
    fn date_filter_uses_the_two_documented_formats() {
        use minijinja::value::{Serde, Value};
        use std::collections::BTreeMap;

        let mut environment = Environment::new();
        register(
            &mut environment,
            Arc::new(ThemeRegistry::default()),
            "missing",
            HashMap::new(),
        );
        let value = "2026-11-27T12:00:00Z"
            .parse::<DateTime<Utc>>()
            .expect("timestamp");
        let mut values = BTreeMap::new();
        values.insert("value".to_owned(), Value::from(Serde(&value)));
        assert_eq!(
            environment
                .render_str("{{ value | date(\"short\") }}", values.clone())
                .expect("short date"),
            "27 Nov 2026"
        );
        assert_eq!(
            environment
                .render_str("{{ value | date(\"long\") }}", values)
                .expect("long date"),
            "27 November 2026"
        );
        let single_digit = "2026-11-07T12:00:00Z"
            .parse::<DateTime<Utc>>()
            .expect("single-digit day");
        let mut single_digit_values = std::collections::BTreeMap::new();
        single_digit_values.insert("value".to_owned(), Value::from(Serde(&single_digit)));
        assert_eq!(
            environment
                .render_str("{{ value | date(\"short\") }}", single_digit_values)
                .expect("unpadded short date"),
            "7 Nov 2026"
        );
    }

    #[test]
    fn missing_translation_returns_its_key() {
        let mut environment = Environment::new();
        register(
            &mut environment,
            Arc::new(ThemeRegistry::default()),
            "missing",
            HashMap::new(),
        );
        assert_eq!(
            environment
                .render_str("{{ \"cart.empty\" | t }}", context! {})
                .expect("missing key fallback"),
            "cart.empty"
        );
    }

    #[test]
    fn unregistered_filter_is_an_error() {
        let environment = Environment::new();
        assert!(environment
            .render_str("{{ 1 | unregistered_t1_5_filter }}", context! {})
            .is_err());
    }
}
