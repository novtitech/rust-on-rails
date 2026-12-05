#[tokio::main]
async fn main() -> std::process::ExitCode {
    rors::run(hello::app()).await
}
