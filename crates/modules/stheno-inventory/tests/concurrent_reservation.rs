use std::sync::Arc;
use stheno_db::create_pool;
use stheno_db::testing::TestDb;
use stheno_inventory::{
    CreateInventoryItemInput, CreateInventoryLevelInput, CreateReservationInput, InventoryService,
};

async fn assert_concurrent_reservations_no_oversell(
    service: &Arc<InventoryService>,
    sku: &str,
    location_id: &str,
    stock: i32,
    concurrent_tasks: usize,
) {
    let item = service
        .create_item(CreateInventoryItemInput {
            sku: Some(sku.to_string()),
            requires_shipping: Some(true),
        })
        .await
        .expect("must create item");

    let item_id = item.id.to_string();

    service
        .create_level(CreateInventoryLevelInput {
            inventory_item_id: item_id.clone(),
            location_id: location_id.to_string(),
            stocked_quantity: stock,
        })
        .await
        .expect("must create level");

    let mut handles = Vec::with_capacity(concurrent_tasks);
    for i in 0..concurrent_tasks {
        let svc = Arc::clone(service);
        let it_id = item_id.clone();
        let loc_id = location_id.to_string();
        let line_item_id = format!("item_{sku}_{i}");

        handles.push(tokio::spawn(async move {
            svc.reserve(CreateReservationInput {
                line_item_id: Some(line_item_id),
                inventory_item_id: it_id,
                location_id: loc_id,
                quantity: 1,
                description: Some(format!("Concurrent order #{i}")),
            })
            .await
        }));
    }

    let mut successes = 0usize;
    let mut failures = 0usize;

    for h in handles {
        match h.await.expect("task must not panic") {
            Ok(_) => successes += 1,
            Err(_) => failures += 1,
        }
    }

    let expected_successes = stock as usize;
    let expected_failures = concurrent_tasks - expected_successes;
    assert_eq!(
        successes, expected_successes,
        "Exactly {expected_successes} reservations must succeed for {stock} units in stock"
    );
    assert_eq!(
        failures, expected_failures,
        "Exactly {expected_failures} reservations must fail"
    );

    let remaining_avail = service
        .get_available_quantity(&item_id, location_id)
        .await
        .expect("must get available quantity");
    assert_eq!(remaining_avail, 0, "Available quantity must be exactly 0");
}

#[tokio::test]
async fn test_concurrent_reservations_never_oversell() {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 20).expect("pool");
    let service = Arc::new(InventoryService::new(pool));

    // 50 concurrent tasks against 10 stocked units
    assert_concurrent_reservations_no_oversell(&service, "SKU-HOT-DROP-1", "loc_east_1", 10, 50)
        .await;

    // 100 concurrent tasks against 1 stocked unit (flash-sale last-unit race)
    assert_concurrent_reservations_no_oversell(
        &service,
        "SKU-LIMITED-EDITION",
        "loc_vault",
        1,
        100,
    )
    .await;

    db.drop().await;
}
