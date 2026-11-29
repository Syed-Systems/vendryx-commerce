use std::collections::BTreeSet;

use serde_json::{json, Value};
use stheno_storefront::schema::{parse_manifest, validate_values, ThemeManifest, ValidationError};

const SECTION_2_2_EXAMPLE: &str = include_str!("fixtures/section-2-2-example.json");
const VALID_OVERRIDES: &str = include_str!("fixtures/valid-overrides.json");

fn example_value() -> Value {
    serde_json::from_str(SECTION_2_2_EXAMPLE).expect("section 2.2 fixture is valid JSON")
}

fn serialize(value: Value) -> String {
    serde_json::to_string(&value).expect("fixture serializes")
}

fn expect_manifest(
    result: Result<ThemeManifest, Vec<ValidationError>>,
    context: &str,
) -> ThemeManifest {
    result.unwrap_or_else(|errors| {
        let paths = errors.iter().map(|error| &error.path).collect::<Vec<_>>();
        panic!("{context}: {paths:?}");
    })
}

fn valid_manifest() -> ThemeManifest {
    expect_manifest(
        parse_manifest(SECTION_2_2_EXAMPLE),
        "section 2.2 example is valid",
    )
}

fn manifest_with_setting(setting: Value) -> ThemeManifest {
    let mut manifest = example_value();
    manifest["sections"]["index"][0]["settings"]
        .as_array_mut()
        .expect("example has section settings")
        .push(setting);
    expect_manifest(
        parse_manifest(&serialize(manifest)),
        "added setting is valid",
    )
}

fn assert_one_path(errors: Vec<ValidationError>, expected_path: &str) {
    assert_eq!(
        errors.len(),
        1,
        "expected one validation error, got {}",
        errors.len()
    );
    assert_eq!(errors[0].path, expected_path);
}

fn assert_manifest_rejected(manifest: Value, expected_path: &str) {
    let errors = parse_manifest(&serialize(manifest)).expect_err("manifest should be rejected");
    assert_one_path(errors, expected_path);
}

fn assert_manifest_reports_path(manifest: Value, expected_path: &str) {
    let errors = parse_manifest(&serialize(manifest)).expect_err("manifest should be rejected");
    assert!(
        errors.iter().any(|error| error.path == expected_path),
        "expected path {expected_path:?}, got {:?}",
        errors.iter().map(|error| &error.path).collect::<Vec<_>>()
    );
}

fn assert_manifest_paths(manifest: Value, expected_paths: &[&str]) {
    let errors = parse_manifest(&serialize(manifest)).expect_err("manifest should be rejected");
    let actual = errors
        .into_iter()
        .map(|error| error.path)
        .collect::<BTreeSet<_>>();
    let expected = expected_paths
        .iter()
        .map(|path| (*path).to_string())
        .collect::<BTreeSet<_>>();
    assert_eq!(actual, expected);
}

fn assert_values_valid(manifest: &ThemeManifest, values: &Value) {
    if let Err(errors) = validate_values(manifest, values) {
        let paths = errors.iter().map(|error| &error.path).collect::<Vec<_>>();
        panic!("merchant values should be valid, got errors at {paths:?}");
    }
}

fn assert_values_rejected(manifest: &ThemeManifest, values: Value, expected_path: &str) {
    let errors =
        validate_values(manifest, &values).expect_err("merchant values should be rejected");
    assert_one_path(errors, expected_path);
}

#[test]
fn accepts_the_section_2_2_example() {
    let manifest = valid_manifest();

    assert_eq!(manifest.schema_version, 1);
    assert_eq!(manifest.id, "hydro-vessel");
    assert_eq!(manifest.name, "Hydro Vessel");
    assert_eq!(manifest.tokens.len(), 5);
    assert_eq!(manifest.sections["index"].len(), 1);
}

#[test]
fn accepts_empty_override_object() {
    assert_values_valid(&valid_manifest(), &json!({}));
}

#[test]
fn accepts_valid_merchant_overrides() {
    let values: Value =
        serde_json::from_str(VALID_OVERRIDES).expect("valid override fixture is valid JSON");
    assert_values_valid(&valid_manifest(), &values);
}

#[test]
fn accepts_text_length_in_characters_not_bytes() {
    let mut manifest = example_value();
    manifest["sections"]["index"][0]["settings"][0]["max_length"] = json!(3);
    manifest["sections"]["index"][0]["settings"][0]["default"] = json!("abc");
    let manifest = expect_manifest(
        parse_manifest(&serialize(manifest)),
        "three-character default is valid",
    );
    let values = json!({ "hero.heading": "\u{96ea}\u{96ea}\u{96ea}" });

    assert_values_valid(&manifest, &values);
}

#[test]
fn accepts_https_and_single_slash_url_overrides() {
    let manifest = manifest_with_setting(json!({
        "id": "link",
        "type": "url",
        "default": null,
        "label": "Link"
    }));

    assert_values_valid(
        &manifest,
        &json!({ "hero.link": "https://shop.example.test/about" }),
    );
    assert_values_valid(&manifest, &json!({ "hero.link": "/about" }));
    assert_values_valid(&manifest, &json!({ "hero.link": "/collections/a&b" }));
}

#[test]
fn accepts_allowed_richtext_tags_and_attributes() {
    let manifest = manifest_with_setting(json!({
        "id": "body",
        "type": "richtext",
        "max_length": 500,
        "default": "<p>About</p>",
        "label": "Body"
    }));
    let values = json!({
        "hero.body": "<p><strong>High</strong><em>quality</em></p><a href=\"/about\">Learn</a>"
    });

    assert_values_valid(&manifest, &values);
}

#[test]
fn rejects_schema_version_other_than_one() {
    let mut manifest = example_value();
    manifest["schema_version"] = json!(2);

    assert_manifest_rejected(manifest, "schema_version");
}

#[test]
fn rejects_non_integer_schema_version() {
    let mut manifest = example_value();
    manifest["schema_version"] = json!("1");

    assert_manifest_rejected(manifest, "schema_version");
}

#[test]
fn rejects_theme_id_outside_pattern() {
    let mut manifest = example_value();
    manifest["id"] = json!("Hydro_Vessel");

    assert_manifest_rejected(manifest, "id");
}

#[test]
fn rejects_empty_theme_name() {
    let mut manifest = example_value();
    manifest["name"] = json!("");

    assert_manifest_rejected(manifest, "name");
}

#[test]
fn rejects_theme_name_over_60_characters() {
    let mut manifest = example_value();
    manifest["name"] = json!("x".repeat(61));

    assert_manifest_rejected(manifest, "name");
}

#[test]
fn rejects_missing_schema_version() {
    let mut manifest = example_value();
    manifest.as_object_mut().unwrap().remove("schema_version");

    assert_manifest_rejected(manifest, "schema_version");
}

#[test]
fn rejects_missing_theme_id() {
    let mut manifest = example_value();
    manifest.as_object_mut().unwrap().remove("id");

    assert_manifest_rejected(manifest, "id");
}

#[test]
fn rejects_missing_theme_name() {
    let mut manifest = example_value();
    manifest.as_object_mut().unwrap().remove("name");

    assert_manifest_rejected(manifest, "name");
}

#[test]
fn rejects_missing_tokens() {
    let mut manifest = example_value();
    manifest.as_object_mut().unwrap().remove("tokens");

    assert_manifest_rejected(manifest, "tokens");
}

#[test]
fn rejects_missing_sections() {
    let mut manifest = example_value();
    manifest.as_object_mut().unwrap().remove("sections");

    assert_manifest_rejected(manifest, "sections");
}

#[test]
fn rejects_tokens_when_not_an_array() {
    let mut manifest = example_value();
    manifest["tokens"] = json!({});

    assert_manifest_rejected(manifest, "tokens");
}

#[test]
fn rejects_sections_when_not_an_object() {
    let mut manifest = example_value();
    manifest["sections"] = json!([]);

    assert_manifest_rejected(manifest, "sections");
}

#[test]
fn rejects_unknown_top_level_property() {
    let mut manifest = example_value();
    manifest["unexpected"] = json!(true);

    assert_manifest_rejected(manifest, "unexpected");
}

#[test]
fn rejects_unknown_token_property() {
    let mut manifest = example_value();
    manifest["tokens"][0]["unexpected"] = json!(true);

    assert_manifest_rejected(manifest, "tokens[0].unexpected");
}

#[test]
fn rejects_unknown_section_property() {
    let mut manifest = example_value();
    manifest["sections"]["index"][0]["unexpected"] = json!(true);

    assert_manifest_rejected(manifest, "sections.index[0].unexpected");
}

#[test]
fn rejects_unknown_section_setting_property() {
    let mut manifest = example_value();
    manifest["sections"]["index"][0]["settings"][0]["unexpected"] = json!(true);

    assert_manifest_rejected(manifest, "sections.index[0].settings[0].unexpected");
}

#[test]
fn rejects_unknown_token_kind() {
    let mut manifest = example_value();
    manifest["tokens"][0]["type"] = json!("gradient");

    assert_manifest_rejected(manifest, "tokens[0].type");
}

#[test]
fn rejects_missing_token_id() {
    let mut manifest = example_value();
    manifest["tokens"][0]
        .as_object_mut()
        .expect("token is an object")
        .remove("id");

    assert_manifest_rejected(manifest, "tokens[0].id");
}

#[test]
fn rejects_missing_token_label() {
    let mut manifest = example_value();
    manifest["tokens"][0]
        .as_object_mut()
        .expect("token is an object")
        .remove("label");

    assert_manifest_rejected(manifest, "tokens[0].label");
}

#[test]
fn rejects_missing_token_kind() {
    let mut manifest = example_value();
    manifest["tokens"][0]
        .as_object_mut()
        .expect("token is an object")
        .remove("type");

    assert_manifest_rejected(manifest, "tokens[0].type");
}

#[test]
fn rejects_token_id_outside_pattern() {
    let mut manifest = example_value();
    manifest["tokens"][0]["id"] = json!("bad-id");

    assert_manifest_rejected(manifest, "tokens[0].id");
}

#[test]
fn rejects_section_setting_id_outside_pattern() {
    let mut manifest = example_value();
    manifest["sections"]["index"][0]["settings"][0]["id"] = json!("BadId");

    assert_manifest_rejected(manifest, "sections.index[0].settings[0].id");
}

#[test]
fn rejects_empty_token_label() {
    let mut manifest = example_value();
    manifest["tokens"][0]["label"] = json!("");

    assert_manifest_rejected(manifest, "tokens[0].label");
}

#[test]
fn rejects_token_label_over_60_characters() {
    let mut manifest = example_value();
    manifest["tokens"][0]["label"] = json!("x".repeat(61));

    assert_manifest_rejected(manifest, "tokens[0].label");
}

#[test]
fn rejects_section_setting_label_over_60_characters() {
    let mut manifest = example_value();
    manifest["sections"]["index"][0]["settings"][0]["label"] = json!("x".repeat(61));

    assert_manifest_rejected(manifest, "sections.index[0].settings[0].label");
}

#[test]
fn rejects_duplicate_token_ids_at_the_second_id() {
    let mut manifest = example_value();
    manifest["tokens"][1]["id"] = json!("ink");

    assert_manifest_rejected(manifest, "tokens[1].id");
}

#[test]
fn rejects_duplicate_setting_ids_at_the_second_id() {
    let mut manifest = example_value();
    manifest["sections"]["index"][0]["settings"][1]["id"] = json!("heading");

    assert_manifest_rejected(manifest, "sections.index[0].settings[1].id");
}

#[test]
fn rejects_range_min_above_max() {
    let mut manifest = example_value();
    manifest["tokens"][1]["min"] = json!(40);

    assert_manifest_reports_path(manifest, "tokens[1].min");
}

#[test]
fn rejects_range_default_below_min() {
    let mut manifest = example_value();
    manifest["tokens"][1]["default"] = json!(-1);

    assert_manifest_rejected(manifest, "tokens[1].default");
}

#[test]
fn rejects_range_default_above_max() {
    let mut manifest = example_value();
    manifest["tokens"][1]["default"] = json!(33);

    assert_manifest_rejected(manifest, "tokens[1].default");
}

#[test]
fn rejects_empty_select_options() {
    let mut manifest = example_value();
    manifest["tokens"][3]["options"] = json!([]);

    assert_manifest_reports_path(manifest, "tokens[3].options");
}

#[test]
fn rejects_select_default_not_in_options() {
    let mut manifest = example_value();
    manifest["tokens"][3]["default"] = json!("unlisted");

    assert_manifest_rejected(manifest, "tokens[3].default");
}

#[test]
fn rejects_empty_font_options() {
    let mut manifest = example_value();
    manifest["tokens"][2]["options"] = json!([]);

    assert_manifest_reports_path(manifest, "tokens[2].options");
}

#[test]
fn rejects_font_default_not_in_options() {
    let mut manifest = example_value();
    manifest["tokens"][2]["default"] = json!("playfair");

    assert_manifest_rejected(manifest, "tokens[2].default");
}

#[test]
fn rejects_unregistered_font_option() {
    let mut manifest = example_value();
    manifest["tokens"][2]["options"][1] = json!("unregistered_font");

    assert_manifest_rejected(manifest, "tokens[2].options[1]");
}

#[test]
fn rejects_invalid_color_default() {
    let mut manifest = example_value();
    manifest["tokens"][0]["default"] = json!("#123");

    assert_manifest_rejected(manifest, "tokens[0].default");
}

#[test]
fn rejects_missing_required_color_default() {
    let mut manifest = example_value();
    manifest["tokens"][0]
        .as_object_mut()
        .expect("color token is an object")
        .remove("default");

    assert_manifest_rejected(manifest, "tokens[0].default");
}

#[test]
fn rejects_invalid_url_default() {
    let mut manifest = example_value();
    manifest["tokens"]
        .as_array_mut()
        .expect("manifest has a token array")
        .push(json!({
            "id": "link",
            "type": "url",
            "default": "javascript:alert(1)",
            "label": "Link"
        }));

    assert_manifest_rejected(manifest, "tokens[5].default");
}

#[test]
fn rejects_disallowed_richtext_default() {
    let mut manifest = example_value();
    manifest["sections"]["index"][0]["settings"]
        .as_array_mut()
        .expect("example has section settings")
        .push(json!({
            "id": "body",
            "type": "richtext",
            "max_length": 500,
            "default": "<script>alert(1)</script>",
            "label": "Body"
        }));

    assert_manifest_rejected(manifest, "sections.index[0].settings[2].default");
}

#[test]
fn rejects_missing_required_section_type() {
    let mut manifest = example_value();
    manifest["sections"]["index"][0]
        .as_object_mut()
        .expect("section is an object")
        .remove("type");

    assert_manifest_rejected(manifest, "sections.index[0].type");
}

#[test]
fn rejects_missing_required_section_settings() {
    let mut manifest = example_value();
    manifest["sections"]["index"][0]
        .as_object_mut()
        .expect("section is an object")
        .remove("settings");

    assert_manifest_rejected(manifest, "sections.index[0].settings");
}

#[test]
fn rejects_missing_required_text_max_length() {
    let mut manifest = example_value();
    manifest["sections"]["index"][0]["settings"][0]
        .as_object_mut()
        .expect("heading setting is an object")
        .remove("max_length");

    assert_manifest_rejected(manifest, "sections.index[0].settings[0].max_length");
}

#[test]
fn returns_all_independent_manifest_errors() {
    let mut manifest = example_value();
    manifest["schema_version"] = json!(2);
    manifest["tokens"][0]["default"] = json!("#123");

    assert_manifest_paths(manifest, &["schema_version", "tokens[0].default"]);
}

#[test]
fn rejects_non_object_override_root_at_dollar_path() {
    assert_values_rejected(&valid_manifest(), json!(42), "$");
}

#[test]
fn rejects_unknown_override_key() {
    assert_values_rejected(
        &valid_manifest(),
        json!({ "not_declared": "value" }),
        "not_declared",
    );
}

#[test]
fn rejects_unknown_section_setting_override_key() {
    assert_values_rejected(
        &valid_manifest(),
        json!({ "hero.not_declared": "value" }),
        "hero.not_declared",
    );
}

#[test]
fn rejects_invalid_color_override() {
    assert_values_rejected(&valid_manifest(), json!({ "ink": "navy" }), "ink");
}

#[test]
fn rejects_non_integer_range_override() {
    assert_values_rejected(
        &valid_manifest(),
        json!({ "radius_card": 16.5 }),
        "radius_card",
    );
}

#[test]
fn rejects_range_override_below_min() {
    assert_values_rejected(
        &valid_manifest(),
        json!({ "radius_card": -1 }),
        "radius_card",
    );
}

#[test]
fn rejects_range_override_above_max() {
    assert_values_rejected(
        &valid_manifest(),
        json!({ "radius_card": 33 }),
        "radius_card",
    );
}

#[test]
fn rejects_option_override_not_in_choices() {
    assert_values_rejected(
        &valid_manifest(),
        json!({ "card_style": "poster" }),
        "card_style",
    );
}

#[test]
fn rejects_text_override_over_max_length() {
    let mut manifest = example_value();
    manifest["sections"]["index"][0]["settings"][0]["max_length"] = json!(3);
    manifest["sections"]["index"][0]["settings"][0]["default"] = json!("abc");
    let manifest = expect_manifest(
        parse_manifest(&serialize(manifest)),
        "three-character default is valid",
    );

    assert_values_rejected(
        &manifest,
        json!({ "hero.heading": "\u{96ea}\u{96ea}\u{96ea}\u{96ea}" }),
        "hero.heading",
    );
}

#[test]
fn rejects_javascript_url() {
    let manifest = manifest_with_setting(json!({
        "id": "link",
        "type": "url",
        "default": null,
        "label": "Link"
    }));

    assert_values_rejected(
        &manifest,
        json!({ "hero.link": "javascript:alert(1)" }),
        "hero.link",
    );
}

#[test]
fn rejects_protocol_relative_url() {
    let manifest = manifest_with_setting(json!({
        "id": "link",
        "type": "url",
        "default": null,
        "label": "Link"
    }));

    assert_values_rejected(
        &manifest,
        json!({ "hero.link": "//evil.example.test" }),
        "hero.link",
    );
}

#[test]
fn rejects_http_url() {
    let manifest = manifest_with_setting(json!({
        "id": "link",
        "type": "url",
        "default": null,
        "label": "Link"
    }));

    assert_values_rejected(
        &manifest,
        json!({ "hero.link": "http://shop.example.test" }),
        "hero.link",
    );
}

#[test]
fn rejects_richtext_disallowed_tag() {
    let manifest = manifest_with_setting(json!({
        "id": "body",
        "type": "richtext",
        "max_length": 500,
        "default": "<p>About</p>",
        "label": "Body"
    }));

    assert_values_rejected(
        &manifest,
        json!({ "hero.body": "<script>alert(1)</script>" }),
        "hero.body",
    );
}

#[test]
fn rejects_richtext_disallowed_attribute() {
    let manifest = manifest_with_setting(json!({
        "id": "body",
        "type": "richtext",
        "max_length": 500,
        "default": "<p>About</p>",
        "label": "Body"
    }));

    assert_values_rejected(
        &manifest,
        json!({ "hero.body": "<p onclick=\"alert(1)\">About</p>" }),
        "hero.body",
    );
}

#[test]
fn returns_all_independent_override_errors() {
    let errors = validate_values(
        &valid_manifest(),
        &json!({ "ink": "navy", "not_declared": "value" }),
    )
    .expect_err("both independent override errors should be returned");
    let actual = errors
        .into_iter()
        .map(|error| error.path)
        .collect::<BTreeSet<_>>();
    let expected = ["ink".to_string(), "not_declared".to_string()]
        .into_iter()
        .collect::<BTreeSet<_>>();

    assert_eq!(actual, expected);
}

#[test]
fn rejects_richtext_link_with_character_reference_in_path() {
    let manifest = manifest_with_setting(json!({
        "id": "body",
        "type": "richtext",
        "max_length": 500,
        "default": "<p>About</p>",
        "label": "Body"
    }));
    assert_values_rejected(
        &manifest,
        json!({ "hero.body": r#"<a href="/&sol;other.example.test">About</a>"# }),
        "hero.body",
    );
}
