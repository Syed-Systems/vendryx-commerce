use std::sync::Arc;

use rust_decimal::Decimal;
use stheno_db::create_pool;
use stheno_db::tenant;
use stheno_db::testing::TestDb;
use stheno_inventory::InventoryService;
use stheno_pricing::{CreatePriceInput, PricingService};
use stheno_product::{
    CreateCategoryInput, CreateCollectionInput, CreateProductInput, CreateVariantInput,
    ProductService, UpdateProductInput,
};
use stheno_region::{CreateRegionInput, RegionService};
use stheno_storefront::loaders::{
    load_category_listing, load_collection_listing, load_home, load_listing, load_product,
    LoaderContext, LoaderError,
};

async fn setup() -> (TestDb, LoaderContext) {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).expect("test pool");
    let context = LoaderContext {
        product_service: Arc::new(ProductService::new(pool.clone())),
        pricing_service: Arc::new(PricingService::new(pool.clone())),
        inventory_service: Arc::new(InventoryService::new(pool.clone())),
        region_service: Arc::new(RegionService::new(pool)),
    };
    (db, context)
}

async fn seed_region(context: &LoaderContext) {
    context
        .region_service
        .create_region(CreateRegionInput {
            name: "United States".to_owned(),
            currency_code: "usd".to_owned(),
            automatic_taxes: Some(false),
            countries: vec!["us".to_owned()],
        })
        .await
        .expect("region");
}

async fn seed_product(context: &LoaderContext, handle: &str, published: bool) -> String {
    let product = context
        .product_service
        .create_product(CreateProductInput {
            title: handle.replace('-', " "),
            handle: Some(handle.to_owned()),
            subtitle: None,
            description: None,
            discountable: Some(true),
        })
        .await
        .expect("product");
    let id = product.id.to_string();

    if published {
        context
            .product_service
            .update_product(
                &id,
                UpdateProductInput {
                    status: Some("published".to_owned()),
                    ..UpdateProductInput::default()
                },
            )
            .await
            .expect("publish product");
    }

    id
}

async fn seed_variant(context: &LoaderContext, product_id: &str) -> String {
    context
        .product_service
        .create_variant(CreateVariantInput {
            product_id: product_id.to_owned(),
            title: "Default".to_owned(),
            sku: None,
            barcode: None,
            option_value_ids: Vec::new(),
        })
        .await
        .expect("variant")
        .id
        .to_string()
}

fn price(currency_code: &str, amount: Decimal) -> CreatePriceInput {
    CreatePriceInput {
        currency_code: currency_code.to_owned(),
        amount,
        min_quantity: None,
        max_quantity: None,
        price_list_id: None,
        rules: None,
    }
}

fn is_not_found(error: LoaderError) -> bool {
    matches!(error, LoaderError::NotFound { .. })
}

#[tokio::test]
async fn product_page_shows_engine_price() {
    let (db, context) = setup().await;

    tenant::scope("storefront_loaders", async {
        seed_region(&context).await;
        let product_id = seed_product(&context, "priced-shirt", true).await;
        let variant_id = seed_variant(&context, &product_id).await;
        context
            .pricing_service
            .set_variant_prices(&variant_id, vec![price("usd", Decimal::new(1995, 2))])
            .await
            .expect("price");

        let page = load_product(&context, "US", "priced-shirt")
            .await
            .expect("product page");
        assert_eq!(page.region.currency_code, "usd");
        assert_eq!(
            page.product.variants[0]
                .calculated_price
                .as_ref()
                .expect("engine price")
                .calculated_amount,
            Decimal::new(1995, 2)
        );
    })
    .await;

    drop(context);
    db.drop().await;
}

#[tokio::test]
async fn unpriced_variant_renders_unavailable_not_zero() {
    let (db, context) = setup().await;

    tenant::scope("storefront_loaders", async {
        seed_region(&context).await;
        let product_id = seed_product(&context, "unpriced-shirt", true).await;
        seed_variant(&context, &product_id).await;

        let page = load_product(&context, "us", "unpriced-shirt")
            .await
            .expect("product page");
        assert!(page.product.variants[0].calculated_price.is_none());
    })
    .await;

    drop(context);
    db.drop().await;
}

#[tokio::test]
async fn draft_product_is_404() {
    let (db, context) = setup().await;

    tenant::scope("storefront_loaders", async {
        seed_region(&context).await;
        seed_product(&context, "draft-shirt", false).await;

        let error = load_product(&context, "us", "draft-shirt")
            .await
            .expect_err("drafts are private");
        assert!(is_not_found(error));
    })
    .await;

    drop(context);
    db.drop().await;
}

#[tokio::test]
async fn unknown_country_is_404() {
    let (db, context) = setup().await;

    tenant::scope("storefront_loaders", async {
        seed_region(&context).await;

        let error = load_listing(&context, "zz", 1)
            .await
            .expect_err("unknown countries have no region");
        assert!(is_not_found(error));
    })
    .await;

    drop(context);
    db.drop().await;
}

#[tokio::test]
async fn listing_paginates_24_per_page() {
    let (db, context) = setup().await;

    tenant::scope("storefront_loaders", async {
        seed_region(&context).await;
        for index in 0..25 {
            let handle = format!("product-{index:02}");
            seed_product(&context, &handle, true).await;
        }

        let home = load_home(&context, "us").await.expect("home");
        assert_eq!(home.products.len(), 24);
        assert_eq!(home.total, 25);
        assert_eq!(home.page, 1);

        let first = load_listing(&context, "us", 1).await.expect("page one");
        let second = load_listing(&context, "us", 2).await.expect("page two");
        assert_eq!(first.products.len(), 24);
        assert_eq!(second.products.len(), 1);
        assert_eq!(second.total, 25);
        assert_eq!(second.page, 2);
    })
    .await;

    drop(context);
    db.drop().await;
}

#[tokio::test]
async fn category_and_collection_pages_only_show_assigned_published_products() {
    let (db, context) = setup().await;

    tenant::scope("storefront_loaders", async {
        seed_region(&context).await;
        let category = context
            .product_service
            .create_category(CreateCategoryInput {
                name: "Apparel".to_owned(),
                handle: Some("apparel".to_owned()),
                parent_category_id: None,
                rank: None,
            })
            .await
            .expect("category");
        let collection = context
            .product_service
            .create_collection(CreateCollectionInput {
                title: "Featured".to_owned(),
                handle: Some("featured".to_owned()),
                metadata: None,
            })
            .await
            .expect("collection");

        let published_id = seed_product(&context, "published-shirt", true).await;
        let draft_id = seed_product(&context, "draft-shirt", false).await;
        seed_product(&context, "unassigned-published-shirt", true).await;
        let category_id = category.id.to_string();
        let collection_id = collection.id.clone();

        context
            .product_service
            .batch_update_category_products(
                &category_id,
                vec![published_id.clone(), draft_id.clone()],
                Vec::new(),
            )
            .await
            .expect("category membership");
        context
            .product_service
            .batch_update_collection_products(
                &collection_id,
                vec![published_id.clone(), draft_id.clone()],
                Vec::new(),
            )
            .await
            .expect("collection membership");

        let category_page = load_category_listing(&context, "us", "apparel", 1)
            .await
            .expect("category page");
        let collection_page = load_collection_listing(&context, "us", "featured", 1)
            .await
            .expect("collection page");

        for products in [
            category_page.listing.products,
            collection_page.listing.products,
        ] {
            assert_eq!(products.len(), 1);
            assert_eq!(products[0].product.id.to_string(), published_id);
            assert_ne!(products[0].product.id.to_string(), draft_id);
        }
        assert_eq!(category_page.listing.total, 1);
        assert_eq!(collection_page.listing.total, 1);
    })
    .await;

    drop(context);
    db.drop().await;
}

#[test]
fn money_filter_formats_exactly() {
    use minijinja::value::{Serde, Value};
    use minijinja::Environment;
    use std::collections::BTreeMap;

    let mut environment = Environment::new();
    stheno_storefront::filters::register(
        &mut environment,
        Arc::new(stheno_storefront::themes::ThemeRegistry::default()),
        "missing",
        std::collections::HashMap::new(),
    );

    let cases = [
        (Decimal::from(20), "USD", "$20.00"),
        (Decimal::from(14400), "BDT", "\u{09F3}14,400"),
        (Decimal::new(12345, 1), "EUR", "\u{20AC}1,234.50"),
        (Decimal::from(7), "JPY", "7.00 JPY"),
    ];
    for (amount, currency, expected) in cases {
        let mut values = BTreeMap::new();
        values.insert("amount".to_owned(), Value::from(Serde(&amount)));
        values.insert("currency".to_owned(), Value::from(currency));
        assert_eq!(
            environment
                .render_str("{{ amount | money(currency) }}", values)
                .expect("formatted money"),
            expected
        );
    }
}

#[test]
fn unregistered_filter_is_an_error() {
    use minijinja::{context, Environment};

    let environment = Environment::new();
    assert!(environment
        .render_str("{{ 1 | unregistered_t1_5_filter }}", context! {})
        .is_err());
}
