use anyhow::Result;
use clap::Parser;
use postgrelcomparer::cli::Args;
use postgrelcomparer::run::run;

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    run(args).await
}
