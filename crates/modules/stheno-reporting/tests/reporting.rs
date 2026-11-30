use chrono::{Duration, NaiveDate, Utc};
use diesel_async::RunQueryDsl;
use rust_decimal_macros::dec;
use stheno_db::create_pool;
use stheno_db::testing::TestDb;
use stheno_reporting::{
    AverageOrderValueReport, OrderPlacedRollupItem, OrdersOverTimeItem, OrdersOverTimeReport,
    RecordOrderDeltaInput, RecordOrderPlacedInput, ReportingService, RevenueOverTimeItem,
    RevenueOverTimeReport, TopProductItem, TopProductsReport,
};

#[derive(diesel::QueryableByName)]
struct TableCheck {
    #[diesel(sql_type = diesel::sql_types::Text)]
    table_name: String,
}

#[tokio::test]
async fn rollup_schema_incremental_and_invalidation() {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).expect("pool");

    // 1. Schema tables exist
    {
        let mut conn = pool.get().await.expect("conn");
        let tables: Vec<TableCheck> = diesel::sql_query(
            "SELECT table_name FROM information_schema.tables WHERE table_schema = 'reporting' ORDER BY table_name;",
        )
        .load(&mut conn)
        .await
        .expect("query tables");

        let table_names: Vec<String> = tables.into_iter().map(|t| t.table_name).collect();
        assert!(table_names.contains(&"daily_rollup".to_string()));
        assert!(table_names.contains(&"daily_product_rollup".to_string()));
    }

    let service = ReportingService::new(pool.clone());

    // 2. Incremental refresh from multiple orders on same day
    let d_inc = NaiveDate::from_ymd_opt(2026, 8, 17).unwrap();
    service
        .record_order_placed(RecordOrderPlacedInput {
            date: d_inc,
            currency: "USD".to_string(),
            total_revenue: dec!(120.00),
            units: 2,
            items: vec![OrderPlacedRollupItem {
                product_id: "prod_1".to_string(),
                title: "Sneakers".to_string(),
                units: 2,
                total_revenue: dec!(120.00),
            }],
        })
        .await
        .expect("order 1");

    service
        .record_order_placed(RecordOrderPlacedInput {
            date: d_inc,
            currency: "USD".to_string(),
            total_revenue: dec!(80.00),
            units: 1,
            items: vec![OrderPlacedRollupItem {
                product_id: "prod_2".to_string(),
                title: "Hoodie".to_string(),
                units: 1,
                total_revenue: dec!(80.00),
            }],
        })
        .await
        .expect("order 2");

    let revenue_rep = service
        .get_revenue_over_time(Some(d_inc), Some(d_inc), "USD", None)
        .await
        .expect("revenue report");
    assert_eq!(revenue_rep.total_revenue, dec!(200.00));
    assert_eq!(revenue_rep.time_series.len(), 1);
    assert_eq!(revenue_rep.time_series[0].revenue, dec!(200.00));

    let orders_rep = service
        .get_orders_over_time(Some(d_inc), Some(d_inc), None)
        .await
        .expect("orders report");
    assert_eq!(orders_rep.total_orders, 2);
    assert_eq!(orders_rep.total_units, 3);

    // 3. Invalidation on order edit, return/refund, and cancel (isolated date)
    let d_inv = NaiveDate::from_ymd_opt(2026, 8, 18).unwrap();
    service
        .record_order_placed(RecordOrderPlacedInput {
            date: d_inv,
            currency: "USD".to_string(),
            total_revenue: dec!(100.00),
            units: 2,
            items: vec![OrderPlacedRollupItem {
                product_id: "prod_x".to_string(),
                title: "Jacket".to_string(),
                units: 2,
                total_revenue: dec!(100.00),
            }],
        })
        .await
        .expect("place order");

    // Edit: +$50, +1 unit, 0 orders
    service
        .record_order_delta(RecordOrderDeltaInput {
            date: d_inv,
            currency: "USD".to_string(),
            delta_revenue: dec!(50.00),
            delta_units: 1,
            delta_orders: 0,
        })
        .await
        .expect("order edit");
    let rev1 = service
        .get_revenue_over_time(Some(d_inv), Some(d_inv), "USD", None)
        .await
        .unwrap();
    assert_eq!(rev1.total_revenue, dec!(150.00));

    // Return & refund: -$50, -1 unit
    service
        .record_order_delta(RecordOrderDeltaInput {
            date: d_inv,
            currency: "USD".to_string(),
            delta_revenue: dec!(-50.00),
            delta_units: -1,
            delta_orders: 0,
        })
        .await
        .expect("return & refund");
    let rev2 = service
        .get_revenue_over_time(Some(d_inv), Some(d_inv), "USD", None)
        .await
        .unwrap();
    assert_eq!(rev2.total_revenue, dec!(100.00));

    // Cancellation: -$100, -2 units, -1 order
    service
        .record_order_delta(RecordOrderDeltaInput {
            date: d_inv,
            currency: "USD".to_string(),
            delta_revenue: dec!(-100.00),
            delta_units: -2,
            delta_orders: -1,
        })
        .await
        .expect("cancellation");
    let rev3 = service
        .get_revenue_over_time(Some(d_inv), Some(d_inv), "USD", None)
        .await
        .unwrap();
    assert_eq!(rev3.total_revenue, dec!(0.00));

    let orders_after_cancel = service
        .get_orders_over_time(Some(d_inv), Some(d_inv), None)
        .await
        .unwrap();
    assert_eq!(orders_after_cancel.total_orders, 0);

    db.drop().await;
}

#[tokio::test]
async fn aggregates_revenue_orders_aov_top_products_and_csv_export() {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).expect("pool");
    let service = ReportingService::new(pool.clone());

    // Revenue & Orders over time (Aug 15-16, multi-currency)
    let d1 = NaiveDate::from_ymd_opt(2026, 8, 15).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2026, 8, 16).unwrap();

    service
        .record_order_placed(RecordOrderPlacedInput {
            date: d1,
            currency: "EUR".to_string(),
            total_revenue: dec!(100.00),
            units: 2,
            items: vec![],
        })
        .await
        .unwrap();
    service
        .record_order_placed(RecordOrderPlacedInput {
            date: d1,
            currency: "USD".to_string(),
            total_revenue: dec!(150.00),
            units: 3,
            items: vec![],
        })
        .await
        .unwrap();
    service
        .record_order_placed(RecordOrderPlacedInput {
            date: d2,
            currency: "USD".to_string(),
            total_revenue: dec!(250.00),
            units: 5,
            items: vec![],
        })
        .await
        .unwrap();

    let rev = service
        .get_revenue_over_time(Some(d1), Some(d2), "USD", None)
        .await
        .expect("revenue report");
    assert_eq!(rev.currency, "USD");
    assert_eq!(rev.total_revenue, dec!(400.00));
    assert_eq!(rev.time_series.len(), 2);
    assert_eq!(rev.time_series[0].date, d1);
    assert_eq!(rev.time_series[0].revenue, dec!(150.00));
    assert_eq!(rev.time_series[1].date, d2);
    assert_eq!(rev.time_series[1].revenue, dec!(250.00));

    let orders = service
        .get_orders_over_time(Some(d1), Some(d2), None)
        .await
        .expect("orders report");
    assert_eq!(orders.total_orders, 3);
    assert_eq!(orders.total_units, 10);
    assert_eq!(orders.time_series.len(), 2);
    assert_eq!(orders.time_series[0].date, d1);
    assert_eq!(orders.time_series[0].order_count, 2);
    assert_eq!(orders.time_series[0].units_sold, 5);
    assert_eq!(orders.time_series[1].date, d2);
    assert_eq!(orders.time_series[1].order_count, 1);
    assert_eq!(orders.time_series[1].units_sold, 5);

    // Average Order Value (Aug 17)
    let d_aov = NaiveDate::from_ymd_opt(2026, 8, 17).unwrap();
    service
        .record_order_placed(RecordOrderPlacedInput {
            date: d_aov,
            currency: "USD".to_string(),
            total_revenue: dec!(100.00),
            units: 1,
            items: vec![],
        })
        .await
        .unwrap();
    service
        .record_order_placed(RecordOrderPlacedInput {
            date: d_aov,
            currency: "USD".to_string(),
            total_revenue: dec!(200.00),
            units: 2,
            items: vec![],
        })
        .await
        .unwrap();

    let aov = service
        .get_average_order_value(Some(d_aov), Some(d_aov), "USD", None)
        .await
        .expect("AOV report");
    assert_eq!(aov.currency, "USD");
    assert_eq!(aov.order_count, 2);
    assert_eq!(aov.total_revenue, dec!(300.00));
    assert_eq!(aov.average_order_value, dec!(150.00));

    // Top Products (Aug 18)
    let d_top = NaiveDate::from_ymd_opt(2026, 8, 18).unwrap();
    service
        .record_order_placed(RecordOrderPlacedInput {
            date: d_top,
            currency: "USD".to_string(),
            total_revenue: dec!(600.00),
            units: 7,
            items: vec![
                OrderPlacedRollupItem {
                    product_id: "prod_shoes".to_string(),
                    title: "Shoes".to_string(),
                    units: 5,
                    total_revenue: dec!(500.00),
                },
                OrderPlacedRollupItem {
                    product_id: "prod_shirt".to_string(),
                    title: "Shirt".to_string(),
                    units: 2,
                    total_revenue: dec!(100.00),
                },
            ],
        })
        .await
        .unwrap();
    service
        .record_order_placed(RecordOrderPlacedInput {
            date: d_top,
            currency: "USD".to_string(),
            total_revenue: dec!(1000.00),
            units: 1,
            items: vec![OrderPlacedRollupItem {
                product_id: "prod_watch".to_string(),
                title: "Watch".to_string(),
                units: 1,
                total_revenue: dec!(1000.00),
            }],
        })
        .await
        .unwrap();

    let top = service
        .get_top_products(Some(d_top), Some(d_top), 2, None)
        .await
        .expect("top products report");
    assert_eq!(top.top_products.len(), 2);
    assert_eq!(top.top_products[0].product_id, "prod_watch");
    assert_eq!(top.top_products[0].total_revenue, dec!(1000.00));
    assert_eq!(top.top_products[1].product_id, "prod_shoes");
    assert_eq!(top.top_products[1].total_revenue, dec!(500.00));

    // CSV export UTF-8 BOM checks (pure formatting on same service instance)
    let rev_csv = service.export_revenue_csv(&RevenueOverTimeReport {
        currency: "USD".to_string(),
        total_revenue: dec!(150.00),
        time_series: vec![RevenueOverTimeItem {
            date: d_aov,
            currency: "USD".to_string(),
            revenue: dec!(150.00),
        }],
    });
    assert!(rev_csv.starts_with('\u{FEFF}'), "Must start with UTF-8 BOM");
    assert!(rev_csv.contains("Date,Currency,Revenue"));
    assert!(rev_csv.contains("2026-08-17,USD,150.00"));

    let orders_csv = service.export_orders_csv(&OrdersOverTimeReport {
        total_orders: 5,
        total_units: 12,
        time_series: vec![OrdersOverTimeItem {
            date: d_aov,
            order_count: 5,
            units_sold: 12,
        }],
    });
    assert!(
        orders_csv.starts_with('\u{FEFF}'),
        "Must start with UTF-8 BOM"
    );
    assert!(orders_csv.contains("Date,Order Count,Units Sold"));
    assert!(orders_csv.contains("2026-08-17,5,12"));

    let top_prod_csv = service.export_top_products_csv(&TopProductsReport {
        top_products: vec![TopProductItem {
            product_id: "prod_1".to_string(),
            title: "Super Sneakers".to_string(),
            units_sold: 10,
            total_revenue: dec!(1200.00),
        }],
    });
    assert!(
        top_prod_csv.starts_with('\u{FEFF}'),
        "Must start with UTF-8 BOM"
    );
    assert!(top_prod_csv.contains("Product ID,Title,Units Sold,Total Revenue"));
    assert!(top_prod_csv.contains("prod_1,\"Super Sneakers\",10,1200.00"));

    let aov_csv = service.export_aov_csv(&AverageOrderValueReport {
        currency: "USD".to_string(),
        average_order_value: dec!(75.50),
        order_count: 4,
        total_revenue: dec!(302.00),
    });
    assert!(aov_csv.starts_with('\u{FEFF}'), "Must start with UTF-8 BOM");
    assert!(aov_csv.contains("Currency,Average Order Value,Order Count,Total Revenue"));
    assert!(aov_csv.contains("USD,75.50,4,302.00"));

    db.drop().await;
}

#[tokio::test]
async fn window_gate_free_and_pro_tier_horizons() {
    let db = TestDb::migrated().await;
    let pool = create_pool(&db.url, 5).expect("pool");
    let service = ReportingService::new(pool.clone());

    let today = Utc::now().date_naive();
    let d_20 = today - Duration::days(20);
    let d_60 = today - Duration::days(60);
    let d_180 = today - Duration::days(180);
    let d_365 = today - Duration::days(365);

    for (date, rev, units) in [
        (d_20, dec!(100.00), 1),
        (d_60, dec!(500.00), 5),
        (d_180, dec!(200.00), 2),
        (d_365, dec!(300.00), 3),
    ] {
        service
            .record_order_placed(RecordOrderPlacedInput {
                date,
                currency: "USD".to_string(),
                total_revenue: rev,
                units,
                items: vec![],
            })
            .await
            .unwrap();
    }

    // 1. Free tier (window_days = 30) clamps even when `from` is None
    let rep_gated_open = service
        .get_revenue_over_time(None, None, "USD", Some(30))
        .await
        .expect("gated open report");
    assert_eq!(rep_gated_open.total_revenue, dec!(100.00));
    assert_eq!(rep_gated_open.time_series.len(), 1);
    assert_eq!(rep_gated_open.time_series[0].date, d_20);

    // 2. Free tier (window_days = 30) clamps even when caller asks for 90 days ago
    let rep_free = service
        .get_revenue_over_time(Some(today - Duration::days(90)), None, "USD", Some(30))
        .await
        .expect("free tier report");
    assert_eq!(rep_free.total_revenue, dec!(100.00));
    assert_eq!(rep_free.time_series.len(), 1);
    assert_eq!(rep_free.time_series[0].date, d_20);

    // 3. Pro tier (window_days = None) retrieves full 365-day history in chronological order
    let rep_pro = service
        .get_revenue_over_time(Some(d_365), None, "USD", None)
        .await
        .expect("pro tier report");
    assert_eq!(rep_pro.total_revenue, dec!(1100.00));
    assert_eq!(rep_pro.time_series.len(), 4);
    assert_eq!(rep_pro.time_series[0].date, d_365);
    assert_eq!(rep_pro.time_series[1].date, d_180);
    assert_eq!(rep_pro.time_series[2].date, d_60);
    assert_eq!(rep_pro.time_series[3].date, d_20);

    db.drop().await;
}
