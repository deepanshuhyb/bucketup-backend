use bucketup_backend::{config::AppConfig, db};

#[tokio::main]
async fn main() {
    let _ = dotenvy::dotenv();
    let cfg = AppConfig::from_env().expect("invalid configuration");
    let pool = db::create_pool(&cfg.database_url)
        .await
        .expect("failed to connect to PostgreSQL");

    sqlx::migrate!("./db/migrations")
        .run(&pool)
        .await
        .expect("failed to run PostgreSQL migrations");

    println!("PostgreSQL migrations applied successfully.");
}
