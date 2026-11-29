//! Cache policy for rendered storefront pages.

use axum::http::{header, HeaderMap, HeaderValue};
use stheno_api_store::cache::public_cache_headers;

/// Wraps the Store API cache tags with the HTML freshness budget.
pub fn page_headers(
    tenant_id: &str,
    entities: &[(&str, &str)],
    include_listing: bool,
) -> HeaderMap {
    let mut headers = public_cache_headers(tenant_id, entities, include_listing);
    if headers.contains_key("cache-tag") {
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, s-maxage=300, stale-while-revalidate=86400"),
        );
    }
    headers
}

/// Keeps personalized responses out of both browser and CDN caches.
pub fn private_headers() -> HeaderMap {
    public_cache_headers("", &[], false)
}
