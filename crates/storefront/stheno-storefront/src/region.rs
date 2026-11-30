//! Country prefix and region resolution for storefront routes.

use stheno_region::{RegionDTO, RegionService};
use stheno_types::Error;

/// Resolves a URL country segment to the tenant region that contains it.
///
/// Matches `country` case-insensitively against each region's `countries`
/// `iso_2` codes, ignoring empty country strings. File-like segments
/// (containing `.`) and empty segments never resolve to a region.
pub async fn resolve_region(
    region_service: &RegionService,
    country: &str,
) -> Result<Option<RegionDTO>, Error> {
    if country.trim().is_empty() || is_file_like_segment(country) {
        return Ok(None);
    }

    let regions = region_service.list_regions().await?;
    Ok(find_region_for_country(regions, country))
}

/// Resolves the redirect country for `GET /` from `CF-IPCountry` or tenant regions.
///
/// If `cf_ipcountry` (trimmed, non-empty) matches any region's country `iso_2`
/// case-insensitively, returns that matched `iso_2` lowercased. Otherwise
/// returns the first non-empty country `iso_2` (lowercased) of the first region
/// that has at least one country, or `None` when no region has a country.
pub async fn resolve_root_country(
    region_service: &RegionService,
    cf_ipcountry: Option<&str>,
) -> Result<Option<String>, Error> {
    let regions = region_service.list_regions().await?;
    Ok(pick_root_country(&regions, cf_ipcountry))
}

/// Returns `true` when a path segment looks like a file name rather than a country code.
pub fn is_file_like_segment(segment: &str) -> bool {
    segment.contains('.')
}

fn find_region_for_country(regions: Vec<RegionDTO>, country: &str) -> Option<RegionDTO> {
    if country.trim().is_empty() || is_file_like_segment(country) {
        return None;
    }

    regions.into_iter().find(|region| {
        region
            .countries
            .iter()
            .any(|c| !c.iso_2.trim().is_empty() && c.iso_2.eq_ignore_ascii_case(country))
    })
}

fn pick_root_country(regions: &[RegionDTO], cf_ipcountry: Option<&str>) -> Option<String> {
    if let Some(candidate) = cf_ipcountry.map(str::trim).filter(|s| !s.is_empty()) {
        for region in regions {
            if let Some(country) = region
                .countries
                .iter()
                .find(|c| !c.iso_2.trim().is_empty() && c.iso_2.eq_ignore_ascii_case(candidate))
            {
                return Some(country.iso_2.to_ascii_lowercase());
            }
        }
    }

    regions.iter().find_map(|region| {
        region
            .countries
            .iter()
            .find(|c| !c.iso_2.trim().is_empty())
            .map(|c| c.iso_2.to_ascii_lowercase())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use stheno_region::CountryDTO;
    use stheno_types::Id;

    fn make_country(iso_2: &str) -> CountryDTO {
        CountryDTO {
            id: Id::new(),
            iso_2: iso_2.to_owned(),
            name: iso_2.to_uppercase(),
            display_name: iso_2.to_uppercase(),
        }
    }

    fn make_region(name: &str, currency_code: &str, countries: Vec<&str>) -> RegionDTO {
        RegionDTO {
            id: Id::new(),
            name: name.to_owned(),
            currency_code: currency_code.to_owned(),
            automatic_taxes: true,
            countries: countries.into_iter().map(make_country).collect(),
            created_at: Utc::now(),
        }
    }

    #[test]
    fn file_like_segments_are_detected() {
        assert!(is_file_like_segment("robots.txt"));
        assert!(is_file_like_segment("favicon.ico"));
        assert!(is_file_like_segment(".well-known"));
        assert!(!is_file_like_segment("us"));
        assert!(!is_file_like_segment("bd"));
    }

    #[test]
    fn find_region_matches_case_insensitively_and_ignores_empty_and_files() {
        let regions = vec![
            make_region("Empty", "usd", vec!["", "  "]),
            make_region("South Asia", "bdt", vec!["BD", "in"]),
        ];

        let matched = find_region_for_country(regions.clone(), "bd");
        assert_eq!(matched.map(|r| r.name), Some("South Asia".to_owned()));

        assert!(find_region_for_country(regions.clone(), "").is_none());
        assert!(find_region_for_country(regions.clone(), "robots.txt").is_none());
        assert!(find_region_for_country(regions, "fr").is_none());
    }

    #[test]
    fn pick_root_country_prefers_cf_ipcountry_then_first_region_country() {
        let regions = vec![
            make_region("No Countries", "eur", vec![]),
            make_region("North America", "usd", vec!["", "US", "CA"]),
            make_region("Bangladesh", "bdt", vec!["BD"]),
        ];

        assert_eq!(
            pick_root_country(&regions, Some(" bd ")),
            Some("bd".to_owned())
        );
        assert_eq!(
            pick_root_country(&regions, Some("fr")),
            Some("us".to_owned())
        );
        assert_eq!(
            pick_root_country(&regions, Some("  ")),
            Some("us".to_owned())
        );
        assert_eq!(pick_root_country(&regions, None), Some("us".to_owned()));
    }

    #[test]
    fn pick_root_country_returns_none_when_no_region_has_countries() {
        assert_eq!(pick_root_country(&[], Some("us")), None);

        let empty_regions = vec![make_region("Empty", "usd", vec!["", "  "])];
        assert_eq!(pick_root_country(&empty_regions, Some("us")), None);
    }
}
