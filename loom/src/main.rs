mod cli;

use clap::Parser;

use crate::cli::Cli;

fn main() {
    let cli = Cli::parse();
    println!("Server: {}", cli.server_addr);
    println!("API:    {}", cli.api_addr);
}
