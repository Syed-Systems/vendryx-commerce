use stheno_cdn_cloudflare::{is_valid_hostname, CloudflareCdn};
use stheno_db::DbPool;
use stheno_platform::PlatformService;
use stheno_store::theme_purge;

/// Delivers one coalesced tenant invalidation per scheduler tick.
pub async fn deliver(
    pool: &DbPool,
    platform: &PlatformService,
    cdn: &CloudflareCdn,
) -> Result<String, String> {
    if !cdn.is_configured() {
        return Ok("CDN purge delivery is disabled".to_owned());
    }
    let Some(claim) = theme_purge::claim(pool)
        .await
        .map_err(|err| err.to_string())?
    else {
        return Ok("no hostname purges due".to_owned());
    };

    let delivery = async {
        let mut hostnames = platform
            .list_tenant_purge_hostnames(&claim.tenant_id, claim.after_hostname.as_deref())
            .await
            .map_err(|err| err.to_string())?;
        let count_before_validation = hostnames.len();
        let next = if count_before_validation == stheno_db::MAX_PAGE_LIMIT {
            hostnames.last().cloned()
        } else {
            None
        };
        hostnames.retain(|hostname| is_valid_hostname(hostname));
        let invalid = count_before_validation - hostnames.len();
        if invalid > 0 {
            tracing::warn!(tenant = %claim.tenant_id, invalid, "ignoring malformed storefront hostnames during CDN purge");
        }
        cdn.purge_hostnames(&hostnames)
            .await
            .map_err(|err| err.to_string())?;
        Ok::<_, String>((hostnames.len(), next))
    }
    .await;
    match delivery {
        Ok((count, next)) => {
            let saved = match next {
                Some(last) => claim.advance(pool, last).await,
                None => claim.complete(pool).await,
            };
            saved.map_err(|err| err.to_string())?;
            Ok(format!("purged {count} storefront hostname(s)"))
        }
        Err(err) => {
            let tenant = claim.tenant_id.clone();
            claim.retry(pool, err.clone()).await.map_err(|retry| {
                format!("could not defer the failed purge for {tenant}: {retry}")
            })?;
            Err(format!("hostname purge for {tenant} will retry: {err}"))
        }
    }
}
