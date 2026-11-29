//! Theme defaults, merchant overrides and CSS custom properties.

use crate::schema::{validate_values, ThemeManifest, TokenKind};
use serde_json::{json, Map, Value};
use std::fmt::Write;

fn default_value(kind: &TokenKind) -> Value {
    match kind {
        TokenKind::Color { default }
        | TokenKind::Select { default, .. }
        | TokenKind::Font { default, .. }
        | TokenKind::Text { default, .. }
        | TokenKind::Richtext { default, .. } => json!(default),
        TokenKind::Range { default, .. } => json!(default),
        TokenKind::Url { default } => json!(default),
        TokenKind::Boolean { default } => json!(default),
        TokenKind::Image => Value::Null,
    }
}

/// Merges declared defaults and valid merchant values.
pub fn merge(manifest: &ThemeManifest, merchant: &Value) -> Map<String, Value> {
    let mut values = Map::new();
    for token in &manifest.tokens {
        values.insert(token.id.clone(), default_value(&token.kind));
    }
    for section in manifest.sections.values().flatten() {
        for setting in &section.settings {
            values.insert(
                format!("{}.{}", section.section_type, setting.id),
                default_value(&setting.kind),
            );
        }
    }
    if let Some(overrides) = merchant.as_object() {
        for (key, value) in overrides {
            if validate_values(manifest, &json!({ (key): value })).is_ok() {
                values.insert(key.clone(), value.clone());
            }
        }
    }
    values
}

/// Returns global settings and the sections declared for a page.
pub fn template_objects(
    manifest: &ThemeManifest,
    merged: &Map<String, Value>,
    page: &str,
) -> (Map<String, Value>, Map<String, Value>) {
    let settings = manifest
        .tokens
        .iter()
        .filter_map(|token| Some((token.id.clone(), merged.get(&token.id)?.clone())))
        .collect();
    let sections = manifest
        .sections
        .get(page)
        .into_iter()
        .flatten()
        .map(|section| {
            let values = section
                .settings
                .iter()
                .filter_map(|setting| {
                    let key = format!("{}.{}", section.section_type, setting.id);
                    Some((setting.id.clone(), merged.get(&key)?.clone()))
                })
                .collect::<Map<_, _>>();
            (section.section_type.clone(), json!({"settings": values}))
        })
        .collect();
    (settings, sections)
}

fn css_component(value: &str) -> String {
    let mut escaped = String::new();
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '%') {
            escaped.push(ch);
        } else {
            // Prevent token values from ending a declaration or the surrounding style element.
            let _ = write!(escaped, "\\{:x} ", u32::from(ch));
        }
    }
    escaped
}

/// Compiles CSS-backed tokens in a stable order.
pub fn style_block(manifest: &ThemeManifest, merged: &Map<String, Value>) -> String {
    let mut tokens: Vec<_> = manifest.tokens.iter().collect();
    tokens.sort_by(|left, right| left.id.cmp(&right.id));
    let mut css = String::from(":root{");
    for token in tokens {
        let Some(value) = merged.get(&token.id) else {
            continue;
        };
        if validate_values(manifest, &json!({ (&token.id): value })).is_err() {
            continue;
        }
        let value = match &token.kind {
            TokenKind::Color { .. } => value.as_str().map(str::to_owned),
            TokenKind::Range { unit, .. } => value
                .as_i64()
                .map(|n| format!("{n}{}", css_component(unit.as_deref().unwrap_or("")))),
            TokenKind::Font { .. } => value
                .as_str()
                .map(|key| format!("var(--font-{})", css_component(key))),
            TokenKind::Select { .. } => value.as_str().map(css_component),
            _ => None,
        };
        if let Some(value) = value {
            let _ = write!(css, "--theme-{}:{value};", css_component(&token.id));
        }
    }
    css.push('}');
    css
}
