#[tokio::main]
async fn main() {
    autobangumi_backend::server::run().await;
}
