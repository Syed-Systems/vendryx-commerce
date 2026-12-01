//! Storefront SEO primitives: canonical URLs, Open Graph metadata, JSON-LD,
//! `robots.txt`, and chunked `sitemap.xml` endpoints.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use serde::Serialize;
use serde_json::{json, Map, Value as JsonValue};
use stheno_api_store::cache::public_cache_headers;
use stheno_api_store::product_expand::{StoreProduct, StoreVariant};
use stheno_api_store::products::is_public;
use stheno_store::StoreService;
use stheno_types::Error;

use crate::cache;
use crate::loaders::LoaderContext;

/// Maximum number of `<url>` entries included in a single sitemap `<urlset>`.
pub const SITEMAP_CHUNK_SIZE: usize = 50_000;

const SITEMAP_CACHE_CONTROL: &str = "public, s-maxage=3600";

/// Dependencies required by the storefront SEO endpoints (`/robots.txt`, `/sitemap.xml`).
#[derive(Clone)]
pub struct SeoState {
    pub store_service: Arc<StoreService>,
    pub loaders: LoaderContext,
}

/// Open Graph head metadata serialized into the template `page.og` context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenGraphMeta {
    pub title: String,
    pub description: Option<String>,
    pub url: String,
    pub image: Option<String>,
    pub kind: &'static str,
}

impl OpenGraphMeta {
    /// Builds Open Graph metadata for a storefront home page.
    pub fn home(
        store_name: &str,
        description: Option<&str>,
        url: impl Into<String>,
        image: Option<&str>,
    ) -> Self {
        Self {
            title: store_name.to_owned(),
            description: clean_non_empty(description).map(str::to_owned),
            url: url.into(),
            image: clean_non_empty(image).map(str::to_owned),
            kind: "website",
        }
    }

    /// Builds Open Graph metadata for a storefront product listing or category page.
    pub fn listing(
        title: impl Into<String>,
        description: Option<&str>,
        url: impl Into<String>,
        image: Option<&str>,
    ) -> Self {
        Self {
            title: title.into(),
            description: clean_non_empty(description).map(str::to_owned),
            url: url.into(),
            image: clean_non_empty(image).map(str::to_owned),
            kind: "website",
        }
    }

    /// Builds Open Graph metadata for a storefront collection page.
    pub fn collection(
        title: impl Into<String>,
        description: Option<&str>,
        url: impl Into<String>,
        image: Option<&str>,
    ) -> Self {
        Self::listing(title, description, url, image)
    }

    /// Builds Open Graph metadata for a merchant-authored store content page.
    pub fn store_page(
        title: impl Into<String>,
        description: Option<&str>,
        url: impl Into<String>,
        image: Option<&str>,
    ) -> Self {
        Self {
            title: title.into(),
            description: clean_non_empty(description).map(str::to_owned),
            url: url.into(),
            image: clean_non_empty(image).map(str::to_owned),
            kind: "article",
        }
    }

    /// Builds Open Graph metadata for a storefront product detail page.
    pub fn product(product: &StoreProduct, url: impl Into<String>) -> Self {
        let image = first_product_image(product).map(str::to_owned);
        Self {
            title: product.product.title.clone(),
            description: clean_non_empty(product.product.description.as_deref()).map(str::to_owned),
            url: url.into(),
            image,
            kind: "product",
        }
    }
}

/// Resolves the request's external origin (`scheme://host`) from `Host` and `X-Forwarded-Proto`.
///
/// Defaults `Host` to `"localhost"` when absent and defaults the scheme to `http` for
/// `localhost` / `127.0.0.1` hosts or `https` otherwise unless `X-Forwarded-Proto` specifies
/// `http` or `https`.
pub fn request_origin(headers: &HeaderMap) -> String {
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.trim_end_matches('/'))
        .filter(|value| !value.is_empty())
        .unwrap_or("localhost");

    let forwarded_proto = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .and_then(|proto| {
            if proto.eq_ignore_ascii_case("http") {
                Some("http")
            } else if proto.eq_ignore_ascii_case("https") {
                Some("https")
            } else {
                None
            }
        });

    let scheme =
        forwarded_proto.unwrap_or_else(|| if is_local_host(host) { "http" } else { "https" });

    format!("{scheme}://{host}")
}

/// Builds a canonical URL (`{origin}{path_without_query}`) by stripping any query string
/// or fragment from `path`.
pub fn canonical_url(headers: &HeaderMap, path: &str) -> String {
    let clean_path = path.split(['?', '#']).next().unwrap_or("");
    let normalized_path = if clean_path.is_empty() {
        "/".to_owned()
    } else if clean_path.starts_with('/') {
        clean_path.to_owned()
    } else {
        format!("/{clean_path}")
    };
    format!("{}{normalized_path}", request_origin(headers))
}

/// Builds a Schema.org `Product` JSON-LD payload using `serde_json`.
///
/// Note on CSP: `application/ld+json` is non-executable metadata under the W3C CSP Level 3 /
/// HTML specification (`script-src` does not execute non-JS data blocks), so it requires no
/// `script-src` hash or `'unsafe-inline'`.
///
/// Any `</` sequence in the serialized JSON is escaped as `<\/` so embedded strings cannot
/// prematurely close the enclosing `<script type="application/ld+json">` tag.
pub fn product_json_ld(
    product: &StoreProduct,
    currency_code: &str,
    canonical_url: &str,
) -> Result<String, Error> {
    let mut payload = Map::new();
    payload.insert(
        "@context".to_owned(),
        JsonValue::String("https://schema.org".to_owned()),
    );
    payload.insert("@type".to_owned(), JsonValue::String("Product".to_owned()));
    payload.insert(
        "name".to_owned(),
        JsonValue::String(product.product.title.clone()),
    );

    if let Some(description) = clean_non_empty(product.product.description.as_deref()) {
        payload.insert(
            "description".to_owned(),
            JsonValue::String(description.to_owned()),
        );
    }

    let images = collect_product_images(product);
    if !images.is_empty() {
        payload.insert(
            "image".to_owned(),
            JsonValue::Array(images.into_iter().map(JsonValue::String).collect()),
        );
    }

    if let Some(sku) = product
        .variants
        .iter()
        .find_map(|variant| clean_non_empty(variant.sku.as_deref()))
    {
        payload.insert("sku".to_owned(), JsonValue::String(sku.to_owned()));
    }

    if let Some((priced_variant, price)) = product.variants.iter().find_map(|variant| {
        variant
            .calculated_price
            .as_ref()
            .map(|price| (variant, price))
    }) {
        let resolved_currency = clean_non_empty(Some(&price.currency_code))
            .unwrap_or(currency_code.trim())
            .to_ascii_uppercase();
        let availability = if variant_in_stock(priced_variant) {
            "https://schema.org/InStock"
        } else {
            "https://schema.org/OutOfStock"
        };
        payload.insert(
            "offers".to_owned(),
            json!({
                "@type": "Offer",
                "url": canonical_url,
                "priceCurrency": resolved_currency,
                "price": price.calculated_amount.to_string(),
                "availability": availability,
            }),
        );
    }

    let serialized = serde_json::to_string(&JsonValue::Object(payload))
        .map_err(|error| Error::Internal(Box::new(error)))?;
    Ok(serialized.replace("</", r"<\/"))
}

/// Formats the tenant `robots.txt` body pointing crawlers to `{origin}/sitemap.xml`.
pub fn render_robots_txt(origin: &str) -> String {
    let origin = origin.trim_end_matches('/');
    format!(
        "User-agent: *\n\
         Allow: /\n\
         Disallow: /*/checkout\n\
         Disallow: /*/account\n\
         Disallow: /*/cart\n\
         Disallow: /_sf/\n\
         Sitemap: {origin}/sitemap.xml\n"
    )
}

/// Renders `/sitemap.xml` as a `<urlset>` when `urls.len() <= chunk_size`, or as a
/// `<sitemapindex>` referencing `/sitemap/1.xml`, `/sitemap/2.xml`, ... otherwise.
pub fn render_sitemap_xml(origin: &str, urls: &[String], chunk_size: usize) -> String {
    let chunk_size = chunk_size.max(1);
    if urls.len() <= chunk_size {
        return render_urlset(urls);
    }

    let origin = origin.trim_end_matches('/');
    let parts = urls.chunks(chunk_size).len();
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for part in 1..=parts {
        let loc = xml_escape(&format!("{origin}/sitemap/{part}.xml"));
        let _ = writeln!(xml, "  <sitemap><loc>{loc}</loc></sitemap>");
    }
    xml.push_str("</sitemapindex>\n");
    xml
}

/// Renders one 1-based `<urlset>` chunk for `/sitemap/{part}.xml`, returning `None` when
/// `part` is zero or out of range.
pub fn render_sitemap_part_xml(urls: &[String], chunk_size: usize, part: usize) -> Option<String> {
    let chunk_size = chunk_size.max(1);
    let zero_based = part.checked_sub(1)?;
    let chunk = urls.chunks(chunk_size).nth(zero_based)?;
    Some(render_urlset(chunk))
}

/// Routes serving `/robots.txt`, `/sitemap.xml`, and `/sitemap/{part}.xml` inside the
/// engine's tenant layer.
pub fn seo_router(state: SeoState) -> Router {
    Router::new()
        .route("/robots.txt", get(robots_txt))
        .route("/sitemap.xml", get(sitemap_index))
        .route("/sitemap/{part}", get(sitemap_part))
        .with_state(state)
}

async fn robots_txt(headers: HeaderMap) -> Response {
    let origin = request_origin(&headers);
    let body = render_robots_txt(&origin);
    let mut response_headers = HeaderMap::new();
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(SITEMAP_CACHE_CONTROL),
    );
    (StatusCode::OK, response_headers, body).into_response()
}

async fn sitemap_index(State(state): State<SeoState>, headers: HeaderMap) -> Response {
    let tenant_id = match stheno_db::tenant::current() {
        Ok(id) => id,
        Err(error) => return internal_error(error),
    };
    let origin = request_origin(&headers);
    let urls = match collect_sitemap_urls(&state, &origin).await {
        Ok(urls) => urls,
        Err(error) => return internal_error(error),
    };
    let xml = render_sitemap_xml(&origin, &urls, SITEMAP_CHUNK_SIZE);
    xml_response(&tenant_id, xml)
}

async fn sitemap_part(
    State(state): State<SeoState>,
    headers: HeaderMap,
    Path(part): Path<String>,
) -> Response {
    let Some(part_number) = parse_sitemap_part(&part) else {
        return not_found();
    };
    let tenant_id = match stheno_db::tenant::current() {
        Ok(id) => id,
        Err(error) => return internal_error(error),
    };
    let origin = request_origin(&headers);
    let urls = match collect_sitemap_urls(&state, &origin).await {
        Ok(urls) => urls,
        Err(error) => return internal_error(error),
    };
    let Some(xml) = render_sitemap_part_xml(&urls, SITEMAP_CHUNK_SIZE, part_number) else {
        return not_found();
    };
    xml_response(&tenant_id, xml)
}

async fn collect_sitemap_urls(state: &SeoState, origin: &str) -> Result<Vec<String>, Error> {
    let regions = state.loaders.region_service.list_regions().await?;
    let mut countries = Vec::new();
    let mut seen_countries = BTreeSet::new();
    for region in regions {
        for country in region.countries {
            let code = country.iso_2.trim().to_ascii_lowercase();
            if !code.is_empty() && seen_countries.insert(code.clone()) {
                countries.push(code);
            }
        }
    }
    if countries.is_empty() {
        return Ok(Vec::new());
    }

    let mut products = Vec::new();
    let page_limit = stheno_db::MAX_PAGE_LIMIT;
    let mut offset = 0usize;
    loop {
        let (batch, total) = state
            .loaders
            .product_service
            .query_published_products_paged(None, None, page_limit, offset)
            .await?;
        let batch_len = batch.len();
        products.extend(batch.into_iter().filter(is_public));
        offset = offset.saturating_add(batch_len);
        if batch_len == 0
            || batch_len < page_limit
            || i64::try_from(offset).map_or(true, |off| off >= total)
        {
            break;
        }
    }

    let categories: Vec<_> = state
        .loaders
        .product_service
        .list_categories()
        .await?
        .into_iter()
        .filter(|category| category.is_active)
        .collect();
    let collections = state.loaders.product_service.list_collections().await?;
    let store_pages: Vec<_> = state
        .store_service
        .list_store_pages()
        .await?
        .into_iter()
        .filter(|page| page.published)
        .collect();

    let origin = origin.trim_end_matches('/');
    let mut urls = Vec::new();
    for country in &countries {
        let encoded_country = encode_path_segment(country);
        urls.push(format!("{origin}/{encoded_country}"));
        urls.push(format!("{origin}/{encoded_country}/store"));
        for product in &products {
            urls.push(format!(
                "{origin}/{encoded_country}/products/{}",
                encode_path_segment(&product.handle)
            ));
        }
        for category in &categories {
            let encoded_handle = encode_nested_path(&category.handle);
            if !encoded_handle.is_empty() {
                urls.push(format!(
                    "{origin}/{encoded_country}/categories/{encoded_handle}"
                ));
            }
        }
        for collection in &collections {
            urls.push(format!(
                "{origin}/{encoded_country}/collections/{}",
                encode_path_segment(&collection.handle)
            ));
        }
        for page in &store_pages {
            if page.handle == "about" {
                urls.push(format!("{origin}/{encoded_country}/about"));
            } else {
                urls.push(format!(
                    "{origin}/{encoded_country}/policies/{}",
                    encode_path_segment(&page.handle)
                ));
            }
        }
    }

    Ok(urls)
}

fn render_urlset(urls: &[String]) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for url in urls {
        let escaped = xml_escape(url);
        let _ = writeln!(xml, "  <url><loc>{escaped}</loc></url>");
    }
    xml.push_str("</urlset>\n");
    xml
}

fn xml_response(tenant_id: &str, xml: String) -> Response {
    let mut response_headers = public_cache_headers(tenant_id, &[], true);
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/xml; charset=utf-8"),
    );
    if response_headers.contains_key("cache-tag") {
        response_headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(SITEMAP_CACHE_CONTROL),
        );
    }
    (StatusCode::OK, response_headers, xml).into_response()
}

fn parse_sitemap_part(segment: &str) -> Option<usize> {
    let digits = segment.strip_suffix(".xml")?;
    if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<usize>().ok().filter(|part| *part >= 1)
}

fn is_local_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    lower == "localhost"
        || lower.starts_with("localhost:")
        || lower == "127.0.0.1"
        || lower.starts_with("127.0.0.1:")
        || lower == "[::1]"
        || lower.starts_with("[::1]:")
}

fn clean_non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn image_url_from_value(value: &JsonValue) -> Option<&str> {
    clean_non_empty(
        value
            .get("url")
            .and_then(JsonValue::as_str)
            .or_else(|| value.as_str()),
    )
}

fn first_product_image(product: &StoreProduct) -> Option<&str> {
    product
        .images
        .iter()
        .find_map(image_url_from_value)
        .or_else(|| clean_non_empty(product.product.thumbnail.as_deref()))
}

fn collect_product_images(product: &StoreProduct) -> Vec<String> {
    let mut urls: Vec<String> = product
        .images
        .iter()
        .filter_map(image_url_from_value)
        .map(str::to_owned)
        .collect();
    if urls.is_empty() {
        if let Some(thumbnail) = clean_non_empty(product.product.thumbnail.as_deref()) {
            urls.push(thumbnail.to_owned());
        }
    }
    urls
}

fn variant_in_stock(variant: &StoreVariant) -> bool {
    !variant.manage_inventory || variant.allow_backorder || variant.inventory_quantity > 0
}

fn encode_path_segment(segment: &str) -> String {
    let encoded: String = url::form_urlencoded::byte_serialize(segment.as_bytes()).collect();
    encoded.replace('+', "%20").replace('.', "%2E")
}

fn encode_nested_path(path: &str) -> String {
    path.split('/')
        .filter(|segment| !segment.is_empty())
        .map(encode_path_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn xml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, cache::private_headers()).into_response()
}

fn internal_error(error: impl std::fmt::Display) -> Response {
    tracing::error!(%error, "could not render storefront seo endpoint");
    (StatusCode::INTERNAL_SERVER_ERROR, cache::private_headers()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use rust_decimal::Decimal;
    use stheno_api_store::product_expand::{
        StoreCalculatedPrice, StoreCalculatedPriceDetail, StoreVariant,
    };
    use stheno_product::ProductDTO;
    use stheno_types::Id;

    fn sample_product(price: Option<Decimal>, in_stock: bool) -> StoreProduct {
        let now = Utc::now();
        StoreProduct {
            product: ProductDTO {
                id: Id::new(),
                title: "Classic Tee </script><script>alert(1)</script>".to_owned(),
                handle: "classic-tee".to_owned(),
                subtitle: None,
                description: Some("Combed cotton jersey".to_owned()),
                status: "published".to_owned(),
                thumbnail: Some("https://cdn.example/thumb.jpg".to_owned()),
                discountable: true,
                created_at: now,
                updated_at: now,
            },
            variants: vec![StoreVariant {
                id: "var_01".to_owned(),
                product_id: "prod_01".to_owned(),
                title: "Medium".to_owned(),
                sku: Some("TEE-M-01".to_owned()),
                barcode: None,
                allow_backorder: false,
                manage_inventory: true,
                inventory_quantity: if in_stock { 5 } else { 0 },
                options: Vec::new(),
                calculated_price: price.map(|amount| StoreCalculatedPrice {
                    id: "pset_01".to_owned(),
                    calculated_amount: amount,
                    original_amount: amount,
                    currency_code: "bdt".to_owned(),
                    is_calculated_price_price_list: false,
                    calculated_price: StoreCalculatedPriceDetail {
                        price_list_type: None,
                    },
                }),
            }],
            options: Vec::new(),
            images: vec![json!({ "url": "https://cdn.example/hero.jpg" })],
        }
    }

    #[test]
    fn request_origin_and_canonical_url_respect_host_proto_and_strip_query() {
        let empty = HeaderMap::new();
        assert_eq!(request_origin(&empty), "http://localhost");
        assert_eq!(
            canonical_url(&empty, "/bd/products/classic-tee?variant=1#top"),
            "http://localhost/bd/products/classic-tee"
        );

        let mut prod_headers = HeaderMap::new();
        prod_headers.insert(header::HOST, HeaderValue::from_static("shop.example.com"));
        assert_eq!(request_origin(&prod_headers), "https://shop.example.com");
        assert_eq!(
            canonical_url(&prod_headers, "/us/store?page=2"),
            "https://shop.example.com/us/store"
        );

        let mut forwarded = HeaderMap::new();
        forwarded.insert(header::HOST, HeaderValue::from_static("127.0.0.1:9000"));
        forwarded.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        assert_eq!(request_origin(&forwarded), "https://127.0.0.1:9000");
    }

    #[test]
    fn open_graph_product_prefers_first_image_over_thumbnail() {
        let product = sample_product(Some(Decimal::new(1999, 2)), true);
        let og =
            OpenGraphMeta::product(&product, "https://shop.example.com/bd/products/classic-tee");
        assert_eq!(og.kind, "product");
        assert_eq!(og.image.as_deref(), Some("https://cdn.example/hero.jpg"));
        assert_eq!(og.description.as_deref(), Some("Combed cotton jersey"));

        let mut fallback = product;
        fallback.images.clear();
        let og_fallback = OpenGraphMeta::product(
            &fallback,
            "https://shop.example.com/bd/products/classic-tee",
        );
        assert_eq!(
            og_fallback.image.as_deref(),
            Some("https://cdn.example/thumb.jpg")
        );
    }

    #[test]
    fn product_json_ld_uses_exact_decimal_price_and_escapes_script_close() {
        let product = sample_product(Some(Decimal::new(1999, 2)), true);
        let raw = product_json_ld(
            &product,
            "bdt",
            "https://shop.example.com/bd/products/classic-tee",
        )
        .expect("json-ld serializes");

        assert!(
            !raw.contains("</"),
            "serialized JSON-LD must escape closing tags: {raw}"
        );
        assert!(raw.contains(r"<\/script>"));

        let parsed: JsonValue = serde_json::from_str(&raw).expect("valid JSON");
        assert_eq!(parsed["@context"], "https://schema.org");
        assert_eq!(parsed["@type"], "Product");
        assert_eq!(parsed["sku"], "TEE-M-01");
        assert_eq!(parsed["offers"]["@type"], "Offer");
        assert_eq!(parsed["offers"]["priceCurrency"], "BDT");
        assert_eq!(
            parsed["offers"]["price"],
            JsonValue::String("19.99".to_owned())
        );
        assert_eq!(
            parsed["offers"]["availability"],
            "https://schema.org/InStock"
        );

        let unpriced = sample_product(None, false);
        let unpriced_raw = product_json_ld(
            &unpriced,
            "usd",
            "https://shop.example.com/us/products/classic-tee",
        )
        .expect("unpriced json-ld serializes");
        let unpriced_parsed: JsonValue = serde_json::from_str(&unpriced_raw).expect("valid JSON");
        assert!(unpriced_parsed.get("offers").is_none());

        let out_of_stock = sample_product(Some(Decimal::new(2500, 2)), false);
        let oos_raw = product_json_ld(
            &out_of_stock,
            "bdt",
            "https://shop.example.com/bd/products/classic-tee",
        )
        .expect("out-of-stock json-ld serializes");
        let oos_parsed: JsonValue = serde_json::from_str(&oos_raw).expect("valid JSON");
        assert_eq!(
            oos_parsed["offers"]["availability"],
            "https://schema.org/OutOfStock"
        );
        assert_eq!(
            oos_parsed["offers"]["price"],
            JsonValue::String("25.00".to_owned())
        );
    }

    #[test]
    fn sitemap_xml_chunks_above_limit_into_index_and_parts() {
        let small = vec![
            "https://shop.example.com/bd".to_owned(),
            "https://shop.example.com/bd/products/a&b".to_owned(),
        ];
        let small_xml = render_sitemap_xml("https://shop.example.com", &small, SITEMAP_CHUNK_SIZE);
        assert!(small_xml.contains("<urlset "));
        assert!(!small_xml.contains("<sitemapindex "));
        assert!(small_xml.contains("<loc>https://shop.example.com/bd/products/a&amp;b</loc>"));

        let large: Vec<String> = (0..=SITEMAP_CHUNK_SIZE)
            .map(|idx| format!("https://shop.example.com/bd/products/item-{idx}"))
            .collect();
        assert_eq!(large.len(), SITEMAP_CHUNK_SIZE + 1);

        let index_xml = render_sitemap_xml("https://shop.example.com", &large, SITEMAP_CHUNK_SIZE);
        assert!(index_xml.contains("<sitemapindex "));
        assert!(index_xml.contains("<loc>https://shop.example.com/sitemap/1.xml</loc>"));
        assert!(index_xml.contains("<loc>https://shop.example.com/sitemap/2.xml</loc>"));
        assert!(!index_xml.contains("/sitemap/3.xml"));

        let part1 = render_sitemap_part_xml(&large, SITEMAP_CHUNK_SIZE, 1).expect("part 1 exists");
        assert!(part1.contains("<urlset "));
        assert_eq!(part1.matches("<url><loc>").count(), SITEMAP_CHUNK_SIZE);

        let part2 = render_sitemap_part_xml(&large, SITEMAP_CHUNK_SIZE, 2).expect("part 2 exists");
        assert_eq!(part2.matches("<url><loc>").count(), 1);
        assert!(part2.contains("item-50000"));

        assert!(render_sitemap_part_xml(&large, SITEMAP_CHUNK_SIZE, 0).is_none());
        assert!(render_sitemap_part_xml(&large, SITEMAP_CHUNK_SIZE, 3).is_none());
    }

    #[test]
    fn robots_txt_disallows_private_paths_and_advertises_sitemap() {
        let body = render_robots_txt("https://shop.example.com");
        assert_eq!(
            body,
            "User-agent: *\n\
             Allow: /\n\
             Disallow: /*/checkout\n\
             Disallow: /*/account\n\
             Disallow: /*/cart\n\
             Disallow: /_sf/\n\
             Sitemap: https://shop.example.com/sitemap.xml\n"
        );
    }

    #[test]
    fn parse_sitemap_part_accepts_positive_unpadded_integers_only() {
        assert_eq!(parse_sitemap_part("1.xml"), Some(1));
        assert_eq!(parse_sitemap_part("12.xml"), Some(12));
        assert_eq!(parse_sitemap_part("0.xml"), None);
        assert_eq!(parse_sitemap_part("01.xml"), None);
        assert_eq!(parse_sitemap_part("-1.xml"), None);
        assert_eq!(parse_sitemap_part("1"), None);
        assert_eq!(parse_sitemap_part("abc.xml"), None);
    }
}
