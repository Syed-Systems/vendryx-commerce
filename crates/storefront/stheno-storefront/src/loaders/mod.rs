//! Tenant-scoped storefront data loaders.

mod home;
mod listing;
mod product;

pub use home::load_home;
pub use listing::{
    load_category_listing, load_collection_listing, load_listing, CategoryListing,
    CollectionListing, ProductListing, PRODUCTS_PER_PAGE,
};
pub use product::{load_product, ProductPage};

use std::fmt;
use std::sync::Arc;

use stheno_api_store::product_expand::{expand_products, StoreProduct};
use stheno_inventory::InventoryService;
use stheno_pricing::PricingService;
use stheno_product::ProductService;
use stheno_region::RegionService;
use stheno_types::Error;

/// Services needed to resolve tenant catalog data into storefront products.
#[derive(Clone)]
pub struct LoaderContext {
    pub product_service: Arc<ProductService>,
    pub pricing_service: Arc<PricingService>,
    pub inventory_service: Arc<InventoryService>,
    pub region_service: Arc<RegionService>,
}

/// The country and region that determine a page's currency and cache identity.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RegionData {
    pub id: String,
    pub country_code: String,
    pub currency_code: String,
}

/// A loader failure that lets the router return a deliberate 404 for absent public data.
#[derive(Debug)]
pub enum LoaderError {
    NotFound { entity: &'static str, id: String },
    Engine(Error),
}

impl fmt::Display for LoaderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { entity, id } => write!(formatter, "{entity} '{id}' was not found"),
            Self::Engine(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for LoaderError {}

impl From<Error> for LoaderError {
    fn from(error: Error) -> Self {
        match error {
            Error::NotFound { entity, id } => Self::NotFound { entity, id },
            error => Self::Engine(error),
        }
    }
}

pub type LoaderResult<T> = std::result::Result<T, LoaderError>;

pub(crate) async fn resolve_region(
    context: &LoaderContext,
    country_code: &str,
) -> LoaderResult<RegionData> {
    let normalized_country = country_code.to_ascii_lowercase();
    let regions = context.region_service.list_regions().await?;
    let region = regions
        .iter()
        .find(|region| {
            region
                .countries
                .iter()
                .any(|country| country.iso_2.eq_ignore_ascii_case(&normalized_country))
        })
        .ok_or_else(|| LoaderError::NotFound {
            entity: "country",
            id: country_code.to_owned(),
        })?;

    Ok(RegionData {
        id: region.id.to_string(),
        country_code: normalized_country,
        currency_code: region.currency_code.to_ascii_lowercase(),
    })
}

pub(crate) async fn expand_catalog_products(
    context: &LoaderContext,
    region: &RegionData,
    products: Vec<stheno_product::ProductDTO>,
) -> LoaderResult<Vec<StoreProduct>> {
    expand_products(
        products,
        &context.product_service,
        &context.pricing_service,
        &context.inventory_service,
        &region.currency_code,
        Some(region.id.clone()),
    )
    .await
    .map_err(Into::into)
}
