use serde_json::json;
use stheno_storefront::schema::{parse_manifest, ThemeManifest};
use stheno_storefront::tokens::{merge, style_block, template_objects};

fn manifest() -> ThemeManifest {
    parse_manifest(&json!({
        "schema_version": 1,
        "id": "test",
        "name": "Test",
        "tokens": [
            {"id":"ink","label":"Ink","type":"color","default":"#111111"},
            {"id":"accent","label":"Accent","type":"color","default":"#205080"},
            {"id":"radius","label":"Radius","type":"range","min":0,"max":20,"default":12,"unit":"px"},
            {"id":"caption","label":"Caption","type":"text","max_length":32,"default":"Theme"}
        ],
        "sections":{"index":[{"type":"hero","settings":[
            {"id":"heading","label":"Heading","type":"text","max_length":32,"default":"Hello"}
        ]}]}
    }).to_string()).unwrap()
}

#[test]
fn merchant_value_overrides_default() {
    let manifest = manifest();
    let values = merge(
        &manifest,
        &json!({"ink":"#222222", "hero.heading":"Welcome"}),
    );
    let (settings, sections) = template_objects(&manifest, &values, "index");
    assert_eq!(settings["ink"], "#222222");
    assert_eq!(sections["hero"]["settings"]["heading"], "Welcome");
}

#[test]
fn invalid_merchant_value_is_rejected_before_css() {
    let manifest = manifest();
    let values = merge(&manifest, &json!({"ink":"</style>", "radius":15}));
    let css = style_block(&manifest, &values);
    assert!(css.contains("--theme-ink:#111111;"));
    assert!(css.contains("--theme-radius:15px;"));
    assert!(!css.contains('<'));
}

#[test]
fn style_block_is_sorted_and_stable() {
    let manifest = manifest();
    let values = merge(&manifest, &json!({}));
    assert_eq!(
        style_block(&manifest, &values),
        ":root{--theme-accent:#205080;--theme-ink:#111111;--theme-radius:12px;}"
    );
}

#[test]
fn text_tokens_are_not_emitted_as_css() {
    let manifest = manifest();
    let values = merge(&manifest, &json!({"caption":"My store"}));
    assert!(!style_block(&manifest, &values).contains("caption"));
    assert_eq!(
        template_objects(&manifest, &values, "index").0["caption"],
        "My store"
    );
}
