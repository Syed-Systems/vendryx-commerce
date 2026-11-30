use stheno_db::diesel_async::RunQueryDsl;
use stheno_db::testing::TestDb;
use stheno_db::{create_pool, tenant};
use stheno_store::{sanitize_richtext, CreateStorePageInput, StoreService, UpdateStorePageInput};
use stheno_types::Error;

#[tokio::test]
async fn rls_isolates_store_pages() {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).expect("pool");
    let first_service = StoreService::new(pool.clone());

    let created = tenant::scope("ten_page_alpha", async {
        first_service
            .create_store_page(CreateStorePageInput {
                handle: "about".to_string(),
                title: "About Alpha".to_string(),
                body: "<p>Alpha story</p>".to_string(),
                published: Some(true),
            })
            .await
    })
    .await
    .expect("create alpha page");
    assert!(created.id.to_string().starts_with("spage_"));

    drop(first_service);
    let second_service = StoreService::new(pool.clone());

    let alpha_pages = tenant::scope("ten_page_alpha", async {
        second_service.list_store_pages().await
    })
    .await
    .expect("list alpha pages");
    assert_eq!(alpha_pages.len(), 1);
    assert_eq!(alpha_pages[0].id, created.id);

    let created_id = created.id.to_string();
    tenant::scope("ten_page_beta", async {
        let beta_list = second_service
            .list_store_pages()
            .await
            .expect("list beta pages");
        assert!(beta_list.is_empty(), "beta must not see alpha pages");

        let by_id = second_service.get_store_page(&created_id).await;
        assert!(matches!(by_id, Err(Error::NotFound { .. })));

        let by_handle = second_service
            .get_published_store_page_by_handle("about")
            .await;
        assert!(matches!(by_handle, Err(Error::NotFound { .. })));

        let update_attempt = second_service
            .update_store_page(
                &created_id,
                UpdateStorePageInput {
                    title: Some("Hijacked".to_string()),
                    ..Default::default()
                },
            )
            .await;
        assert!(matches!(update_attempt, Err(Error::NotFound { .. })));

        let delete_attempt = second_service.delete_store_page(&created_id).await;
        assert!(matches!(delete_attempt, Err(Error::NotFound { .. })));

        let raw_affected = tenant::with_tenant_conn(&pool, |conn| {
            Box::pin(async move {
                stheno_db::diesel::sql_query(
                    "UPDATE store.store_page SET title = 'hijacked' WHERE handle = 'about'",
                )
                .execute(conn)
                .await
                .map_err(|err| Error::Database(err.to_string()))
            })
        })
        .await
        .expect("beta raw update");
        assert_eq!(raw_affected, 0, "RLS must block cross-tenant UPDATE");
    })
    .await;

    let still_alpha = tenant::scope("ten_page_alpha", async {
        second_service.get_store_page(&created_id).await
    })
    .await
    .expect("alpha page remains intact");
    assert_eq!(still_alpha.title, "About Alpha");

    db.drop().await;
}

#[tokio::test]
async fn unpublished_page_is_404() {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).expect("pool");
    let service = StoreService::new(pool);

    tenant::scope("ten_page_drafts", async {
        let draft = service
            .create_store_page(CreateStorePageInput {
                handle: "privacy-policy".to_string(),
                title: "Privacy Policy".to_string(),
                body: "<p>Draft policy copy.</p>".to_string(),
                published: Some(false),
            })
            .await
            .expect("create draft page");
        assert!(!draft.published);

        let admin_read = service
            .get_store_page(&draft.id.to_string())
            .await
            .expect("admin can read draft page");
        assert_eq!(admin_read.handle, "privacy-policy");

        let public_draft = service
            .get_published_store_page_by_handle("privacy-policy")
            .await;
        assert!(
            matches!(public_draft, Err(Error::NotFound { .. })),
            "unpublished page must return NotFound"
        );

        let published = service
            .update_store_page(
                &draft.id.to_string(),
                UpdateStorePageInput {
                    published: Some(true),
                    ..Default::default()
                },
            )
            .await
            .expect("publish page");
        assert!(published.published);

        let public_live = service
            .get_published_store_page_by_handle("privacy-policy")
            .await
            .expect("published page is readable by handle");
        assert_eq!(public_live.title, "Privacy Policy");

        service
            .delete_store_page(&draft.id.to_string())
            .await
            .expect("soft delete page");

        assert!(matches!(
            service.get_store_page(&draft.id.to_string()).await,
            Err(Error::NotFound { .. })
        ));
        assert!(matches!(
            service
                .get_published_store_page_by_handle("privacy-policy")
                .await,
            Err(Error::NotFound { .. })
        ));

        let recreated = service
            .create_store_page(CreateStorePageInput {
                handle: "privacy-policy".to_string(),
                title: "Privacy Policy v2".to_string(),
                body: "<p>Replacement policy.</p>".to_string(),
                published: Some(true),
            })
            .await
            .expect("handle can be reused after soft delete");
        assert_eq!(recreated.title, "Privacy Policy v2");
    })
    .await;

    db.drop().await;
}

#[tokio::test]
async fn richtext_is_sanitized() {
    let valid = "<p><strong>Bold</strong> and <em>italic</em> with <a href='/about'>internal</a> and <a href=\"https://example.com/terms\">external</a>.</p>";
    let normalized = sanitize_richtext(valid).expect("allowed richtext passes");
    assert_eq!(
        normalized,
        "<p><strong>Bold</strong> and <em>italic</em> with <a href=\"/about\">internal</a> and <a href=\"https://example.com/terms\">external</a>.</p>"
    );

    for unsafe_input in [
        "<script>alert(1)</script>",
        "<p onclick=\"alert(1)\">Hi</p>",
        "<img src=\"/x.png\">",
        "<a href=\"javascript:alert(1)\">Click</a>",
        "<a href=\"//evil.example/path\">Click</a>",
        "<a href=\"http://insecure.example\">Click</a>",
        "<a href=\"/&sol;evil.example\">Click</a>",
        "<p>Unclosed",
        "<p><p>Nested paragraph</p></p>",
        "<a href=\"/a\"><a href=\"/b\">Nested link</a></a>",
    ] {
        assert!(
            matches!(sanitize_richtext(unsafe_input), Err(Error::Invalid { .. })),
            "expected unsafe richtext to be rejected: {unsafe_input}"
        );
    }

    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).expect("pool");
    let service = StoreService::new(pool);

    tenant::scope("ten_page_sanitize", async {
        let rejected = service
            .create_store_page(CreateStorePageInput {
                handle: "terms".to_string(),
                title: "Terms".to_string(),
                body: "<p>Hi</p><script>alert(1)</script>".to_string(),
                published: Some(true),
            })
            .await;
        assert!(matches!(rejected, Err(Error::Invalid { .. })));

        let created = service
            .create_store_page(CreateStorePageInput {
                handle: "terms".to_string(),
                title: "Terms".to_string(),
                body: "<p>Safe <a href='/about'>link</a></p>".to_string(),
                published: Some(true),
            })
            .await
            .expect("valid page saves");
        assert_eq!(created.body, "<p>Safe <a href=\"/about\">link</a></p>");

        let bad_update = service
            .update_store_page(
                &created.id.to_string(),
                UpdateStorePageInput {
                    body: Some("<p onmouseover=\"x()\">Bad</p>".to_string()),
                    ..Default::default()
                },
            )
            .await;
        assert!(matches!(bad_update, Err(Error::Invalid { .. })));
    })
    .await;

    db.drop().await;
}
