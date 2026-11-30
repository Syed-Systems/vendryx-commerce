use serde_json::json;
use std::sync::Arc;
use stheno_db::create_pool;
use stheno_db::testing::TestDb;
use stheno_db::QuotaCounter;
use stheno_flows::{
    build_create_product_quota_saga, build_create_seat_quota_saga, CheckQuotaStep,
    QuotaReconciliationJob,
};
use stheno_product::ProductService;
use stheno_user::UserService;
use stheno_workflow::SagaCoordinator;

#[tokio::test]
async fn check_quota_step_atomic_enforcement_and_error_message() {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).expect("pool");
    let counter = QuotaCounter::new(pool.clone());

    let step = Arc::new(CheckQuotaStep::new(counter.clone(), "products", Some(5)));
    let mut saga = SagaCoordinator::new();
    saga.add_step(step);

    // Consume 3 units and verify scoped counter reads 3 under RLS
    for i in 1..=3 {
        let res = saga
            .execute(
                &format!("tx_{i}"),
                "check-quota",
                json!({ "title": format!("Prod {i}") }),
            )
            .await;
        assert!(res.is_ok());
    }
    assert_eq!(counter.usage_scoped("products").await.expect("usage"), 3);

    // Consume 2 more units to hit limit = 5
    for i in 4..=5 {
        let res = saga
            .execute(
                &format!("tx_{i}"),
                "check-quota",
                json!({ "title": format!("Prod {i}") }),
            )
            .await;
        assert!(res.is_ok());
    }
    assert_eq!(counter.usage_scoped("products").await.expect("usage"), 5);

    // 6th unit must fail with structured over-quota message + upgrade CTA
    let res6 = saga
        .execute("tx_6", "check-quota", json!({ "title": "Prod 6" }))
        .await;
    assert!(res6.is_err());
    let err_str = res6.unwrap_err().to_string();
    assert!(err_str.contains("Product limit reached (5)"));
    assert!(err_str.contains("Upgrade to Pro"));

    db.drop().await;
}

#[tokio::test]
async fn product_and_seat_quota_boundary_enforcement() {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).expect("pool");
    let counter = QuotaCounter::new(pool.clone());
    let product_service = Arc::new(ProductService::new(pool.clone()));
    let user_service = Arc::new(UserService::new(pool.clone()));

    // Product quota boundary (limit = 10 -> 10 succeed, 11th rejected)
    let product_limit = 10;
    let product_saga = build_create_product_quota_saga(
        product_service.clone(),
        counter.clone(),
        Some(product_limit),
    );
    for i in 1..=product_limit {
        let res = product_saga
            .execute(
                &format!("tx_p_{i}"),
                "create-product",
                json!({ "title": format!("Product {i}"), "handle": format!("prod-{i}") }),
            )
            .await;
        assert!(res.is_ok(), "Product {i} within limit must succeed");
    }
    let res11 = product_saga
        .execute(
            "tx_p_11",
            "create-product",
            json!({ "title": "Product 11", "handle": "prod-11" }),
        )
        .await;
    assert!(res11.is_err(), "11th product must be rejected");
    assert!(res11
        .unwrap_err()
        .to_string()
        .contains("Product limit reached (10)"));
    assert_eq!(
        product_service.list_products().await.expect("list").len(),
        10
    );

    // Staff seat quota boundary (limit = 2 -> 2 succeed, 3rd rejected)
    let seat_saga = build_create_seat_quota_saga(user_service.clone(), counter.clone(), Some(2));
    for (i, email, role) in [
        (1, "staff1@example.com", "admin"),
        (2, "staff2@example.com", "member"),
    ] {
        let res = seat_saga
            .execute(
                &format!("tx_u_{i}"),
                "create-user",
                json!({ "email": email, "role": role }),
            )
            .await;
        assert!(res.is_ok());
    }
    let res3 = seat_saga
        .execute(
            "tx_u_3",
            "create-user",
            json!({ "email": "staff3@example.com", "role": "member" }),
        )
        .await;
    assert!(res3.is_err());
    assert!(res3
        .unwrap_err()
        .to_string()
        .contains("Staff seat limit reached (2)"));
    assert_eq!(user_service.list_users().await.expect("list").len(), 2);

    db.drop().await;
}

#[tokio::test]
async fn quota_100_parallel_creates_against_limit_of_10() {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 20).expect("pool");
    let counter = QuotaCounter::new(pool.clone());
    let product_service = Arc::new(ProductService::new(pool.clone()));

    let limit = 10;
    let mut handles = Vec::new();

    for i in 0..100 {
        let ps = product_service.clone();
        let qc = counter.clone();
        handles.push(tokio::spawn(async move {
            let saga = build_create_product_quota_saga(ps, qc, Some(limit));
            saga.execute(
                &format!("tx_conc_{i}"),
                "create-product",
                json!({ "title": format!("Parallel Prod {i}"), "handle": format!("parallel-prod-{i}") }),
            )
            .await
        }));
    }

    let mut successes = 0;
    let mut failures = 0;

    for handle in handles {
        match handle.await.unwrap() {
            Ok(_) => successes += 1,
            Err(_) => failures += 1,
        }
    }

    assert_eq!(successes, 10, "Exactly 10 parallel creates must succeed");
    assert_eq!(failures, 90, "Exactly 90 parallel creates must be rejected");

    let products = product_service.list_products().await.expect("list");
    assert_eq!(products.len(), 10);
    assert_eq!(counter.usage_scoped("products").await.expect("usage"), 10);

    db.drop().await;
}

#[tokio::test]
async fn quota_reconciliation_detects_drift_and_reconciles() {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).expect("pool");
    let counter = QuotaCounter::new(pool.clone());
    let job = QuotaReconciliationJob::new(counter.clone());

    counter
        .set_usage_scoped("products", 15)
        .await
        .expect("set 15");

    let actual_count = 12;
    let drift_detected = job
        .reconcile_resource("products", actual_count)
        .await
        .expect("reconcile");
    assert!(drift_detected, "Reconciliation must detect drift");

    let corrected = counter.usage_scoped("products").await.expect("get usage");
    assert_eq!(corrected, 12, "Counter must be corrected to actual count");

    let drift_again = job
        .reconcile_resource("products", actual_count)
        .await
        .expect("reconcile again");
    assert!(!drift_again, "No drift should be detected when in sync");

    db.drop().await;
}
