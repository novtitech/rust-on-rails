#[tokio::main]
async fn main() -> std::process::ExitCode {
    rors::run(ecommerce::app()).await
}
