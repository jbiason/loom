mod cli;
mod ui;

use clap::Parser;
use tokio::net::TcpListener;

use crate::cli::Cli;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let cli = Cli::parse();

    let listener = TcpListener::bind(cli.server_addr).await?;
    println!("Loom listening on http://{}", cli.server_addr);

    topcoat::serve(listener, ui::router()).await
}
