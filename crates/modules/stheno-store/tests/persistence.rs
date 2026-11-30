use serde_json::json;
use stheno_db::create_pool;
use stheno_db::tenant;
use stheno_db::testing::TestDb;
use stheno_store::StoreService;

#[tokio::test]
async fn theme_settings_outlive_the_service_instance() {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).expect("pool");
    let theme_id = "maison-cuir".to_string();
    let values = json!({"color_primary": "#ff7a00", "show_banner": true});

    let first_service = StoreService::new(pool.clone());
    let service_for_save = first_service.clone();
    let save_pool = pool.clone();
    let theme_for_save = theme_id.clone();
    let values_for_save = values.clone();
    let saved = tenant::scope("ten_theme_alpha", async move {
        tenant::with_tenant_conn(&save_pool, move |conn| {
            Box::pin(async move {
                service_for_save
                    .save_active_theme_setting_on(
                        conn,
                        &theme_for_save,
                        &values_for_save,
                        "usr_theme_editor",
                    )
                    .await
            })
        })
        .await
    })
    .await
    .expect("save and activate theme");
    assert!(saved.is_active);
    assert_eq!(saved.theme_id, theme_id);
    assert_eq!(saved.values, values);

    drop(first_service);
    let second_service = StoreService::new(pool.clone());
    let same_tenant_service = second_service.clone();
    let active = tenant::scope("ten_theme_alpha", async move {
        same_tenant_service.read_active_theme_setting().await
    })
    .await
    .expect("read active theme")
    .expect("active theme should persist across service instances");
    assert_eq!(active.theme_id, "maison-cuir");
    assert_eq!(
        active.values,
        json!({"color_primary": "#ff7a00", "show_banner": true})
    );
    assert_eq!(active.updated_by.as_deref(), Some("usr_theme_editor"));

    let failed_service = second_service.clone();
    let failed_pool = pool.clone();
    let failed_activation = tenant::scope("ten_theme_alpha", async move {
        tenant::with_tenant_conn(&failed_pool, move |conn| {
            Box::pin(async move {
                let mut conn = conn;
                failed_service
                    .set_active_theme(&mut conn, "missing-theme")
                    .await
            })
        })
        .await
    })
    .await;
    assert!(failed_activation.is_err());

    let verify_service = second_service.clone();
    let still_active = tenant::scope("ten_theme_alpha", async move {
        verify_service.read_active_theme_setting().await
    })
    .await
    .expect("read after rejected activation")
    .expect("existing active theme must remain selected");
    assert_eq!(still_active.theme_id, "maison-cuir");

    let other_tenant_active = tenant::scope("ten_theme_beta", async move {
        second_service.read_active_theme_setting().await
    })
    .await
    .expect("read other tenant");
    assert!(
        other_tenant_active.is_none(),
        "row-level security must keep another tenant's saved theme invisible"
    );

    db.drop().await;
}
