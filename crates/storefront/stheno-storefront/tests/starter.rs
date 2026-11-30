use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Extension, Router,
};
use rust_decimal::Decimal;
use std::{ffi::OsString, path::Path, sync::Arc};
use stheno_api_core::entitlements::{Tier, TierConfig};
use stheno_db::{create_pool, tenant, testing::TestDb};
use stheno_inventory::InventoryService;
use stheno_pricing::{dto::CreatePriceInput, PricingService};
use stheno_product::{
    CreateCategoryInput, CreateCollectionInput, CreateProductInput, CreateVariantInput,
    ProductService, UpdateProductInput,
};
use stheno_region::{CreateRegionInput, RegionService};
use stheno_store::{dto::UpsertBrandingInput, StoreService};
use stheno_storefront::{loaders::LoaderContext, storefront_router, StorefrontContext};
use tower::ServiceExt;

struct Env {
    name: &'static str,
    previous: Option<OsString>,
}

impl Env {
    fn set(name: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let previous = std::env::var_os(name);
        std::env::set_var(name, value);
        Self { name, previous }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => std::env::set_var(self.name, value),
            None => std::env::remove_var(self.name),
        }
    }
}

async fn get(router: &Router, path: &str) -> (StatusCode, axum::http::HeaderMap, String) {
    let response = router
        .clone()
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let body = to_bytes(body, 1024 * 1024).await.unwrap();
    (
        parts.status,
        parts.headers,
        String::from_utf8(body.to_vec()).unwrap(),
    )
}

#[tokio::test]
async fn starter_renders_home_listing_and_product() {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 4).unwrap();
    let store_service = Arc::new(StoreService::new(pool.clone()));
    store_service
        .upsert_branding(UpsertBrandingInput {
            store_name: Some("Fixture <Store>".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    let region_service = Arc::new(RegionService::new(pool.clone()));
    region_service
        .create_region(CreateRegionInput {
            name: "United States".to_owned(),
            currency_code: "usd".to_owned(),
            automatic_taxes: None,
            countries: vec!["us".to_owned()],
        })
        .await
        .unwrap();
    let product_service = Arc::new(ProductService::new(pool.clone()));
    let (priced, draft) = (
        product_service
            .create_product(CreateProductInput {
                title: "A real catalog product".to_owned(),
                handle: Some("catalog-product".to_owned()),
                ..Default::default()
            })
            .await
            .unwrap(),
        product_service
            .create_product(CreateProductInput {
                title: "A hidden draft".to_owned(),
                handle: Some("hidden-draft".to_owned()),
                ..Default::default()
            })
            .await
            .unwrap(),
    );
    let handle = priced.handle.clone();
    let priced_id = priced.id.to_string();
    product_service
        .update_product(
            &priced_id,
            UpdateProductInput {
                status: Some("published".to_owned()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let category = product_service
        .create_category(CreateCategoryInput {
            name: "Fixture category".to_owned(),
            handle: Some("fixture-category".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    product_service
        .batch_update_category_products(
            &category.id.to_string(),
            vec![priced_id.clone(), draft.id.to_string()],
            Vec::new(),
        )
        .await
        .unwrap();
    let collection = product_service
        .create_collection(CreateCollectionInput {
            title: "Fixture collection".to_owned(),
            handle: Some("fixture-collection".to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
    product_service
        .batch_update_collection_products(
            &collection.id,
            vec![priced_id.clone(), draft.id.to_string()],
            Vec::new(),
        )
        .await
        .unwrap();
    let variant = product_service
        .create_variant(CreateVariantInput {
            product_id: priced_id,
            title: "Regular".to_owned(),
            sku: None,
            barcode: None,
            option_value_ids: Vec::new(),
        })
        .await
        .unwrap();
    let pricing_service = Arc::new(PricingService::new(pool.clone()));
    pricing_service
        .set_variant_prices(
            &variant.id.to_string(),
            vec![CreatePriceInput {
                currency_code: "usd".to_owned(),
                amount: Decimal::new(2599, 2),
                min_quantity: None,
                max_quantity: None,
                price_list_id: None,
                rules: None,
            }],
        )
        .await
        .unwrap();

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../themes");
    let _directory = Env::set("STHENO_THEMES_DIR", root);
    let _starter = Env::set("STHENO_THEMES_INCLUDE_STARTER", "1");
    let entitlements = TierConfig::from_toml(include_str!("../../../../config/tiers.toml"))
        .unwrap()
        .resolve(Tier::Free, &Default::default())
        .unwrap();
    let router = storefront_router(StorefrontContext {
        store_service: store_service.clone(),
        loaders: LoaderContext {
            product_service,
            region_service,
            pricing_service,
            inventory_service: Arc::new(InventoryService::new(pool.clone())),
        },
        store_api: None,
    })
    .layer(Extension(Arc::new(entitlements)));

    let (status, _, before_appearance) = get(&router, "/us").await;
    assert_eq!(status, StatusCode::OK);
    assert!(before_appearance.contains("Objects for everyday rituals"));
    tenant::with_tenant_conn(&pool, move |conn| {
        Box::pin(async move {
            store_service
                .save_active_theme_setting_on(
                    conn,
                    "starter",
                    &serde_json::json!({"canvas":"#E0E0E0","hero.heading":"Merchant heading"}),
                    "fixture-owner",
                )
                .await
        })
    })
    .await
    .unwrap();
    let (status, _, after_appearance) = get(&router, "/us").await;
    assert_eq!(status, StatusCode::OK);
    assert!(after_appearance.contains("Merchant heading"));
    assert!(after_appearance.contains("--theme-canvas:#E0E0E0;"));

    for path in [
        "/us".to_owned(),
        "/us/store".to_owned(),
        "/us/categories/fixture-category".to_owned(),
        "/us/collections/fixture-collection".to_owned(),
        format!("/us/products/{handle}"),
    ] {
        let (status, headers, html) = get(&router, &path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {html}");
        assert!(html.contains("Fixture &lt;Store&gt;"), "{path}: {html}");
        assert!(html.contains("A real catalog product"), "{path}: {html}");
        assert!(html.contains("Powered by Vendryx"), "{path}: {html}");
        assert!(!html.contains("A hidden draft"), "{path}: {html}");
        assert!(!headers.contains_key(header::SET_COOKIE));
        assert!(headers["cache-tag"]
            .to_str()
            .unwrap()
            .contains(&format!(":product:{handle}")));
        let (_, rest) = html.split_once("<style>").unwrap();
        if path == "/us" {
            let (_, asset) = html.split_once("<link rel=\"stylesheet\" href=\"").unwrap();
            let (encoded, _) = asset.split_once('"').unwrap();
            // MiniJinja escapes forward slashes. Follow the URL as the browser sees it.
            let url = encoded.replace("&#x2f;", "/");
            assert!(url.starts_with("/theme-assets/starter/"), "{url}");
            let (status, asset_headers, _) = get(&router, &url).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(
                asset_headers[header::CACHE_CONTROL],
                "public, max-age=31536000, immutable"
            );
        }
        let (style, _) = rest.split_once("</style>").unwrap();
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        use sha2::{Digest, Sha256};
        let hash = STANDARD.encode(Sha256::digest(style.as_bytes()));
        assert!(headers["content-security-policy"]
            .to_str()
            .unwrap()
            .contains(&format!("'sha256-{hash}'")));

        if path.starts_with("/us/products/") {
            assert!(html.contains("$25.99"), "{path}: {html}");
        } else {
            assert!(headers["cache-tag"].to_str().unwrap().contains(":listing"));
        }
    }

    for path in ["/zz".to_owned(), format!("/us/products/{}", draft.handle)] {
        let (status, headers, _) = get(&router, &path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
    }
    drop(router);
    drop(pool);
    db.drop().await;
}
