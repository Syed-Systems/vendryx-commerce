//! Theme manifest parsing and merchant-value validation.
//!
//! Serde's default object handling is supplemented with duplicate-key and
//! semantic checks before a manifest reaches the renderer.

use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Number, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

const FONT_CATALOG: &str = include_str!("../../../../docs/FONTS.md");

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ThemeManifest {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub tokens: Vec<TokenDef>,
    pub sections: BTreeMap<String, Vec<SectionDef>>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct TokenDef {
    pub id: String,
    pub label: String,
    #[serde(flatten)]
    pub kind: TokenKind,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SectionDef {
    #[serde(rename = "type")]
    pub section_type: String,
    pub settings: Vec<TokenDef>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TokenKind {
    Color {
        default: String,
    },
    Range {
        min: i64,
        max: i64,
        default: i64,
        unit: Option<String>,
    },
    Select {
        options: Vec<String>,
        default: String,
    },
    Font {
        options: Vec<String>,
        default: String,
    },
    Text {
        max_length: usize,
        default: String,
    },
    Richtext {
        max_length: usize,
        default: String,
    },
    Image,
    Url {
        default: Option<String>,
    },
    Boolean {
        default: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    pub path: String,
    pub message: String,
}

/// Parses a theme manifest and reports independent errors at their field paths.
pub fn parse_manifest(json: &str) -> Result<ThemeManifest, Vec<ValidationError>> {
    let value = match serde_json::from_str::<UniqueJsonValue>(json) {
        Ok(value) => value.0,
        Err(error) => {
            return Err(vec![ValidationError {
                path: "$".to_owned(),
                message: format!("invalid JSON: {error}"),
            }]);
        }
    };

    let mut errors = Vec::new();
    validate_manifest_value(&value, &mut errors);
    if !errors.is_empty() {
        return Err(errors);
    }

    serde_json::from_value(value).map_err(|error| {
        vec![ValidationError {
            path: "$".to_owned(),
            message: format!("invalid theme manifest: {error}"),
        }]
    })
}

/// Validates merchant overrides against the manifest’s declared settings.
pub fn validate_values(
    manifest: &ThemeManifest,
    values: &Value,
) -> Result<(), Vec<ValidationError>> {
    let Some(values) = values.as_object() else {
        return Err(vec![ValidationError {
            path: "$".to_owned(),
            message: "expected an object of merchant override values".to_owned(),
        }]);
    };

    let mut definitions: BTreeMap<String, Vec<&TokenDef>> = BTreeMap::new();
    for token in &manifest.tokens {
        definitions.entry(token.id.clone()).or_default().push(token);
    }
    for sections in manifest.sections.values() {
        for section in sections {
            for setting in &section.settings {
                let key = format!("{}.{}", section.section_type, setting.id);
                definitions.entry(key).or_default().push(setting);
            }
        }
    }

    let mut errors = Vec::new();
    for (key, value) in values {
        let Some(tokens) = definitions.get(key) else {
            push_error(&mut errors, key.to_owned(), "unknown merchant override key");
            continue;
        };
        for token in tokens {
            validate_override(token, value, key, &mut errors);
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

#[derive(Debug)]
struct UniqueJsonValue(Value);

impl<'de> Deserialize<'de> for UniqueJsonValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(UniqueJsonValueVisitor)
    }
}

struct UniqueJsonValueVisitor;

impl<'de> Visitor<'de> for UniqueJsonValueVisitor {
    type Value = UniqueJsonValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value without duplicate object keys")
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(UniqueJsonValue(Value::Null))
    }

    fn visit_none<E>(self) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(UniqueJsonValue(Value::Null))
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(UniqueJsonValue(Value::Bool(value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(UniqueJsonValue(Value::Number(Number::from(value))))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(UniqueJsonValue(Value::Number(Number::from(value))))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        match Number::from_f64(value) {
            Some(value) => Ok(UniqueJsonValue(Value::Number(value))),
            None => Err(E::custom("invalid JSON number")),
        }
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(UniqueJsonValue(Value::String(value.to_owned())))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(UniqueJsonValue(Value::String(value)))
    }

    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        while let Some(value) = sequence.next_element::<UniqueJsonValue>()? {
            values.push(value.0);
        }
        Ok(UniqueJsonValue(Value::Array(values)))
    }

    fn visit_map<A>(self, mut mapping: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut values = Map::new();
        while let Some(key) = mapping.next_key::<String>()? {
            if values.contains_key(&key) {
                return Err(<A::Error as de::Error>::custom(format!(
                    "duplicate object key {key:?}"
                )));
            }
            let value = mapping.next_value::<UniqueJsonValue>()?;
            values.insert(key, value.0);
        }
        Ok(UniqueJsonValue(Value::Object(values)))
    }
}

fn validate_manifest_value(value: &Value, errors: &mut Vec<ValidationError>) {
    let Some(object) = value.as_object() else {
        push_error(errors, "$", "expected a theme manifest object");
        return;
    };

    check_unknown_fields(
        object,
        &["schema_version", "id", "name", "tokens", "sections"],
        "",
        errors,
    );
    require_fields(
        object,
        &["schema_version", "id", "name", "tokens", "sections"],
        "",
        errors,
    );

    if let Some(version) = object.get("schema_version") {
        if version.as_u64() != Some(1) {
            push_error(errors, "schema_version", "must be the integer 1");
        }
    }
    if let Some(id) = read_string(object, "id", "id", errors) {
        if !valid_theme_id(id) {
            push_error(errors, "id", "must match ^[a-z][a-z0-9-]{1,40}$");
        }
    }
    if let Some(name) = read_string(object, "name", "name", errors) {
        let length = name.chars().count();
        if !(1..=60).contains(&length) {
            push_error(errors, "name", "must contain between 1 and 60 characters");
        }
    }

    if let Some(tokens) = object.get("tokens") {
        match tokens.as_array() {
            Some(tokens) => {
                let mut ids = BTreeSet::new();
                for (index, token) in tokens.iter().enumerate() {
                    validate_token_def(token, &format!("tokens[{index}]"), &mut ids, errors);
                }
            }
            None => push_error(errors, "tokens", "must be an array"),
        }
    }

    if let Some(sections) = object.get("sections") {
        match sections.as_object() {
            Some(sections) => {
                for (page, page_sections) in sections {
                    let page_path = field_path("sections", page);
                    match page_sections.as_array() {
                        Some(page_sections) => {
                            for (index, section) in page_sections.iter().enumerate() {
                                validate_section(section, &index_path(&page_path, index), errors);
                            }
                        }
                        None => push_error(errors, page_path, "must be an array of sections"),
                    }
                }
            }
            None => push_error(errors, "sections", "must be an object"),
        }
    }
}

fn validate_section(value: &Value, path: &str, errors: &mut Vec<ValidationError>) {
    let Some(object) = value.as_object() else {
        push_error(errors, path, "must be a section object");
        return;
    };

    check_unknown_fields(object, &["type", "settings"], path, errors);
    require_fields(object, &["type", "settings"], path, errors);

    if let Some(section_type) = object.get("type") {
        if section_type.as_str().is_none() {
            push_error(errors, field_path(path, "type"), "must be a string");
        }
    }

    if let Some(settings) = object.get("settings") {
        match settings.as_array() {
            Some(settings) => {
                let mut ids = BTreeSet::new();
                for (index, setting) in settings.iter().enumerate() {
                    validate_token_def(
                        setting,
                        &index_path(&field_path(path, "settings"), index),
                        &mut ids,
                        errors,
                    );
                }
            }
            None => push_error(
                errors,
                field_path(path, "settings"),
                "must be an array of token definitions",
            ),
        }
    }
}

fn validate_token_def(
    value: &Value,
    path: &str,
    ids: &mut BTreeSet<String>,
    errors: &mut Vec<ValidationError>,
) {
    let Some(object) = value.as_object() else {
        push_error(errors, path, "must be a token definition object");
        return;
    };

    let token_type = match object.get("type") {
        Some(Value::String(token_type)) if supported_token_type(token_type) => {
            Some(token_type.as_str())
        }
        Some(Value::String(_)) => {
            push_error(
                errors,
                field_path(path, "type"),
                "must be one of color, range, select, font, text, richtext, image, url, boolean",
            );
            None
        }
        Some(_) => {
            push_error(errors, field_path(path, "type"), "must be a string");
            None
        }
        None => {
            push_error(errors, field_path(path, "type"), "is required");
            None
        }
    };

    check_unknown_fields(object, token_fields(token_type), path, errors);
    require_fields(object, &["id", "label"], path, errors);
    if let Some(token_type) = token_type {
        require_fields(object, required_variant_fields(token_type), path, errors);
    }

    if let Some(id) = read_string(object, "id", &field_path(path, "id"), errors) {
        if !valid_token_id(id) {
            push_error(
                errors,
                field_path(path, "id"),
                "must match ^[a-z][a-z0-9_]{0,40}$",
            );
        } else if !ids.insert(id.to_owned()) {
            push_error(
                errors,
                field_path(path, "id"),
                "must be unique within this token list",
            );
        }
    }
    if let Some(label) = read_string(object, "label", &field_path(path, "label"), errors) {
        let length = label.chars().count();
        if !(1..=60).contains(&length) {
            push_error(
                errors,
                field_path(path, "label"),
                "must contain between 1 and 60 characters",
            );
        }
    }

    let Some(token_type) = token_type else {
        return;
    };

    match token_type {
        "color" => {
            if let Some(default) =
                read_string(object, "default", &field_path(path, "default"), errors)
            {
                if !valid_color(default) {
                    push_error(
                        errors,
                        field_path(path, "default"),
                        "must be #RRGGBB or #RRGGBBAA",
                    );
                }
            }
        }
        "range" => {
            let min = read_i64(object, "min", path, errors);
            let max = read_i64(object, "max", path, errors);
            let default = read_i64(object, "default", path, errors);
            if let Some(unit) = object.get("unit") {
                if !unit.is_null() && unit.as_str().is_none() {
                    push_error(errors, field_path(path, "unit"), "must be a string or null");
                }
            }
            if let (Some(min), Some(max)) = (min, max) {
                if min > max {
                    push_error(errors, field_path(path, "min"), "must not exceed max");
                } else if let Some(default) = default {
                    if default < min || default > max {
                        push_error(
                            errors,
                            field_path(path, "default"),
                            "must be between min and max, inclusive",
                        );
                    }
                }
            }
        }
        "select" => {
            let options = read_options(object, path, false, errors);
            let default = read_string(object, "default", &field_path(path, "default"), errors);
            if let (Some((options, options_valid)), Some(default)) = (options, default) {
                if options_valid && !options.contains(&default) {
                    push_error(
                        errors,
                        field_path(path, "default"),
                        "must be one of options",
                    );
                }
            }
        }
        "font" => {
            let options = read_options(object, path, true, errors);
            let default = read_string(object, "default", &field_path(path, "default"), errors);
            if let Some(default) = default {
                if !is_curated_font(default) {
                    push_error(
                        errors,
                        field_path(path, "default"),
                        "must be a key in the curated font catalog",
                    );
                }
            }
            if let (Some((options, options_valid)), Some(default)) = (options, default) {
                if options_valid && !options.contains(&default) {
                    push_error(
                        errors,
                        field_path(path, "default"),
                        "must be one of options",
                    );
                }
            }
        }
        "text" | "richtext" => {
            let max_length = read_usize(object, "max_length", path, errors);
            let default = read_string(object, "default", &field_path(path, "default"), errors);
            if let Some(default) = default {
                if let Some(max_length) = max_length {
                    if default.chars().count() > max_length {
                        push_error(
                            errors,
                            field_path(path, "default"),
                            "exceeds max_length in characters",
                        );
                    }
                }
                if token_type == "richtext" {
                    if let Err(reason) = validate_richtext(default) {
                        push_error(
                            errors,
                            field_path(path, "default"),
                            format!("contains unsafe richtext: {reason}"),
                        );
                    }
                }
            }
        }
        "image" => {}
        "url" => match object.get("default") {
            Some(Value::Null) | None => {}
            Some(Value::String(default)) => {
                if !is_safe_url(default) {
                    push_error(
                        errors,
                        field_path(path, "default"),
                        "must be https:// or a same-origin path beginning with one /",
                    );
                }
            }
            Some(_) => push_error(
                errors,
                field_path(path, "default"),
                "must be a string or null",
            ),
        },
        "boolean" => {
            if let Some(default) = object.get("default") {
                if !default.is_boolean() {
                    push_error(errors, field_path(path, "default"), "must be a boolean");
                }
            }
        }
        _ => {}
    }
}

fn validate_override(
    token: &TokenDef,
    value: &Value,
    path: &str,
    errors: &mut Vec<ValidationError>,
) {
    match &token.kind {
        TokenKind::Color { .. } => match value.as_str() {
            Some(value) if valid_color(value) => {}
            Some(_) => push_error(errors, path, "must be #RRGGBB or #RRGGBBAA"),
            None => push_error(errors, path, "must be a color string"),
        },
        TokenKind::Range { min, max, .. } => match value.as_i64() {
            Some(value) if min <= max && value >= *min && value <= *max => {}
            Some(_) => push_error(errors, path, "must be an integer between min and max"),
            None => push_error(errors, path, "must be an integer"),
        },
        TokenKind::Select { options, .. } => match value.as_str() {
            Some(value) if options.iter().any(|option| option == value) => {}
            Some(_) => push_error(errors, path, "must be one of the declared options"),
            None => push_error(errors, path, "must be a string"),
        },
        TokenKind::Font { options, .. } => match value.as_str() {
            Some(value)
                if is_curated_font(value) && options.iter().any(|option| option == value) => {}
            Some(_) => push_error(errors, path, "must be one of the curated declared fonts"),
            None => push_error(errors, path, "must be a string"),
        },
        TokenKind::Text { max_length, .. } => match value.as_str() {
            Some(value) if value.chars().count() <= *max_length => {}
            Some(_) => push_error(errors, path, "exceeds max_length in characters"),
            None => push_error(errors, path, "must be a string"),
        },
        TokenKind::Richtext { max_length, .. } => match value.as_str() {
            Some(value) => {
                if value.chars().count() > *max_length {
                    push_error(errors, path, "exceeds max_length in characters");
                }
                if let Err(reason) = validate_richtext(value) {
                    push_error(errors, path, format!("contains unsafe richtext: {reason}"));
                }
            }
            None => push_error(errors, path, "must be a string"),
        },
        TokenKind::Image => {
            if value.as_str().is_none() {
                push_error(errors, path, "must be an image reference string");
            }
        }
        TokenKind::Url { .. } => match value.as_str() {
            Some(value) if is_safe_url(value) => {}
            Some(_) => push_error(
                errors,
                path,
                "must be https:// or a same-origin path beginning with one /",
            ),
            None => push_error(errors, path, "must be a URL string"),
        },
        TokenKind::Boolean { .. } => {
            if !value.is_boolean() {
                push_error(errors, path, "must be a boolean");
            }
        }
    }
}

fn token_fields(token_type: Option<&str>) -> &'static [&'static str] {
    match token_type {
        Some("color") => &["id", "type", "label", "default"],
        Some("range") => &["id", "type", "label", "min", "max", "default", "unit"],
        Some("select") | Some("font") => &["id", "type", "label", "options", "default"],
        Some("text") | Some("richtext") => &["id", "type", "label", "max_length", "default"],
        Some("image") => &["id", "type", "label"],
        Some("url") => &["id", "type", "label", "default"],
        Some("boolean") => &["id", "type", "label", "default"],
        _ => &[
            "id",
            "type",
            "label",
            "default",
            "min",
            "max",
            "unit",
            "options",
            "max_length",
        ],
    }
}

fn required_variant_fields(token_type: &str) -> &'static [&'static str] {
    match token_type {
        "color" | "boolean" => &["default"],
        "range" => &["min", "max", "default"],
        "select" | "font" => &["options", "default"],
        "text" | "richtext" => &["max_length", "default"],
        "image" | "url" => &[],
        _ => &[],
    }
}

fn supported_token_type(token_type: &str) -> bool {
    matches!(
        token_type,
        "color" | "range" | "select" | "font" | "text" | "richtext" | "image" | "url" | "boolean"
    )
}

fn read_options<'a>(
    object: &'a Map<String, Value>,
    path: &str,
    fonts_only: bool,
    errors: &mut Vec<ValidationError>,
) -> Option<(Vec<&'a str>, bool)> {
    let value = object.get("options")?;
    let options_path = field_path(path, "options");
    let Some(items) = value.as_array() else {
        push_error(errors, options_path, "must be an array of strings");
        return None;
    };

    let mut options = Vec::with_capacity(items.len());
    let mut valid = true;
    if items.is_empty() {
        push_error(
            errors,
            options_path.as_str(),
            "must contain at least one option",
        );
        valid = false;
    }
    for (index, item) in items.iter().enumerate() {
        let item_path = index_path(&options_path, index);
        match item.as_str() {
            Some(option) => {
                if fonts_only && !is_curated_font(option) {
                    push_error(
                        errors,
                        item_path,
                        "must be a key in the curated font catalog",
                    );
                    valid = false;
                }
                options.push(option);
            }
            None => {
                push_error(errors, item_path, "must be a string");
                valid = false;
            }
        }
    }
    Some((options, valid))
}

fn read_string<'a>(
    object: &'a Map<String, Value>,
    key: &str,
    path: &str,
    errors: &mut Vec<ValidationError>,
) -> Option<&'a str> {
    match object.get(key) {
        Some(Value::String(value)) => Some(value),
        Some(_) => {
            push_error(errors, path, "must be a string");
            None
        }
        None => None,
    }
}

fn read_i64(
    object: &Map<String, Value>,
    key: &str,
    parent_path: &str,
    errors: &mut Vec<ValidationError>,
) -> Option<i64> {
    let value = object.get(key)?;
    match value.as_i64() {
        Some(value) => Some(value),
        None => {
            push_error(
                errors,
                field_path(parent_path, key),
                "must be a signed 64-bit integer",
            );
            None
        }
    }
}

fn read_usize(
    object: &Map<String, Value>,
    key: &str,
    parent_path: &str,
    errors: &mut Vec<ValidationError>,
) -> Option<usize> {
    let value = object.get(key)?;
    match value.as_u64().and_then(|value| usize::try_from(value).ok()) {
        Some(value) => Some(value),
        None => {
            push_error(
                errors,
                field_path(parent_path, key),
                "must be a non-negative integer",
            );
            None
        }
    }
}

fn check_unknown_fields(
    object: &Map<String, Value>,
    allowed: &[&str],
    parent_path: &str,
    errors: &mut Vec<ValidationError>,
) {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            push_error(errors, field_path(parent_path, key), "unknown field");
        }
    }
}

fn require_fields(
    object: &Map<String, Value>,
    required: &[&str],
    parent_path: &str,
    errors: &mut Vec<ValidationError>,
) {
    for key in required {
        if !object.contains_key(*key) {
            push_error(errors, field_path(parent_path, key), "is required");
        }
    }
}

fn valid_theme_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    (2..=41).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

fn valid_token_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=41).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_')
}

fn valid_color(value: &str) -> bool {
    let digits = value.strip_prefix('#').unwrap_or_default();
    matches!(digits.len(), 6 | 8) && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_curated_font(value: &str) -> bool {
    FONT_CATALOG.lines().any(|line| {
        let Some(cell) = line.split('|').nth(1).map(str::trim) else {
            return false;
        };
        let Some(key) = cell
            .strip_prefix(char::from(96))
            .and_then(|cell| cell.strip_suffix(char::from(96)))
        else {
            return false;
        };
        !key.is_empty()
            && key
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
            && key == value
    })
}

fn is_safe_url(value: &str) -> bool {
    if value.is_empty()
        || value.contains('\\')
        || value
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return false;
    }

    if value.starts_with('/') {
        return !value.starts_with("//");
    }

    let Some(authority_and_path) = value.strip_prefix("https://") else {
        return false;
    };
    let authority = authority_and_path
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.is_empty()
        || authority.starts_with(':')
        || authority.contains('@')
        || authority.contains('&')
    {
        return false;
    }

    if authority.starts_with('[') {
        let Some(close) = authority.find(']') else {
            return false;
        };
        if close == 1 {
            return false;
        }
        let remainder = &authority[close + 1..];
        return remainder.is_empty()
            || (remainder.starts_with(':') && remainder[1..].parse::<u16>().is_ok());
    }

    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => (host, Some(port)),
        Some(_) => return false,
        None => (authority, None),
    };
    !host.is_empty()
        && host != "."
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
        && port.map(|port| port.parse::<u16>().is_ok()).unwrap_or(true)
}

fn validate_richtext(value: &str) -> Result<(), &'static str> {
    let mut offset = 0;
    let mut open_tags: Vec<&'static str> = Vec::new();

    while offset < value.len() {
        let Some(relative_start) = value[offset..].find('<') else {
            break;
        };
        offset += relative_start;
        let tail = &value[offset..];
        let Some(relative_end) = tail.find('>') else {
            return Err("tag is not closed");
        };
        let tag = &tail[1..relative_end];

        if let Some(closing) = tag.strip_prefix('/') {
            if !matches!(closing, "p" | "strong" | "em" | "a") {
                return Err("tag is not allowed");
            }
            match open_tags.pop() {
                Some(open) if open == closing => {}
                _ => return Err("closing tag does not match an open tag"),
            }
        } else if matches!(tag, "p" | "strong" | "em") {
            if tag == "p" && open_tags.contains(&"p") {
                return Err("paragraph tags cannot be nested");
            }
            open_tags.push(match tag {
                "p" => "p",
                "strong" => "strong",
                _ => "em",
            });
        } else if let Some(href) = anchor_href(tag) {
            if open_tags.contains(&"a") {
                return Err("anchor tags cannot be nested");
            }
            // HTML can decode character references before interpreting a link.
            let path = href.split(['?', '#']).next().unwrap_or_default();
            if !is_safe_url(href) || (href.starts_with('/') && path.contains('&')) {
                return Err("anchor href is not a safe URL");
            }
            open_tags.push("a");
        } else {
            return Err("tag or attribute is not allowed");
        }
        offset += relative_end + 1;
    }

    if open_tags.is_empty() {
        Ok(())
    } else {
        Err("tag is not closed")
    }
}

fn anchor_href(tag: &str) -> Option<&str> {
    let attribute = tag.strip_prefix("a href=")?;
    let quote = attribute.as_bytes().first().copied()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let value = &attribute[1..];
    let end = value.find(char::from(quote))?;
    if !value[end + 1..].is_empty() {
        return None;
    }
    Some(&value[..end])
}

fn field_path(parent: &str, field: &str) -> String {
    if parent.is_empty() {
        field.to_owned()
    } else {
        format!("{parent}.{field}")
    }
}

fn index_path(parent: &str, index: usize) -> String {
    format!("{parent}[{index}]")
}

fn push_error(
    errors: &mut Vec<ValidationError>,
    path: impl Into<String>,
    message: impl Into<String>,
) {
    errors.push(ValidationError {
        path: path.into(),
        message: message.into(),
    });
}
