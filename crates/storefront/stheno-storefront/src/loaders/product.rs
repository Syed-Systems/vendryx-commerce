use stheno_api_store::product_expand::StoreProduct;
use stheno_api_store::products::is_public;

use super::{
    expand_catalog_products, resolve_region, LoaderContext, LoaderError, LoaderResult, RegionData,
};

/// A public product and the region that determines its price.
#[derive(Debug, serde::Serialize)]
pub struct ProductPage {
    pub region: RegionData,
    pub product: StoreProduct,
}

/// Loads a single public product by handle using the Store API product expansion path.
pub async fn load_product(
    context: &LoaderContext,
    country_code: &str,
    handle: &str,
) -> LoaderResult<ProductPage> {
    let region = resolve_region(context, country_code).await?;
    let (products, _) = context
        .product_service
        .query_products_paged(Some(handle), None, None, 1, 0)
        .await?;

    let product = products
        .into_iter()
        .find(is_public)
        .ok_or_else(|| LoaderError::NotFound {
            entity: "product",
            id: handle.to_owned(),
        })?;

    let product = expand_catalog_products(context, &region, vec![product])
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| LoaderError::NotFound {
            entity: "product",
            id: handle.to_owned(),
        })?;

    Ok(ProductPage { region, product })
}
