use super::{load_listing, LoaderContext, LoaderResult, ProductListing};

/// Loads the first public product page for the requested storefront country.
pub async fn load_home(
    context: &LoaderContext,
    country_code: &str,
) -> LoaderResult<ProductListing> {
    load_listing(context, country_code, 1).await
}
