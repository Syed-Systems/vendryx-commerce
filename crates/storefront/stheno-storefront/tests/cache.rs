use axum::http::header;
use stheno_storefront::cache::{page_headers, private_headers};

#[test]
fn product_page_carries_product_tag() {
    let headers = page_headers("ten_first", &[("product", "boots")], false);
    assert_eq!(headers["cache-tag"], "tenant:ten_first:product:boots");
    assert_eq!(
        headers[header::CACHE_CONTROL],
        "public, s-maxage=300, stale-while-revalidate=86400"
    );
}

#[test]
fn listing_page_carries_listing_tag() {
    let headers = page_headers("ten_first", &[("product", "boots")], true);
    assert_eq!(
        headers["cache-tag"],
        "tenant:ten_first:product:boots,tenant:ten_first:listing"
    );
    assert_eq!(
        headers["surrogate-key"],
        "tenant:ten_first:product:boots tenant:ten_first:listing"
    );
}

#[test]
fn public_pages_never_set_cookie() {
    assert!(!page_headers("ten_first", &[], true).contains_key(header::SET_COOKIE));
}

#[test]
fn cart_page_is_no_store() {
    let headers = private_headers();
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
    assert!(!headers.contains_key("cache-tag"));
}
