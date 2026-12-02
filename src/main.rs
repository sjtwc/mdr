use clap::Parser;

#[derive(Debug, Parser)]
#[command(
    name = "mdr",
    version,
    about = "A fast, native Markdown reader for Kitty-compatible terminals",
    long_about = None,
)]
struct Cli {}

fn main() {
    Cli::parse();
    println!(
        "mdr {} — scaffold only; the viewer is not implemented yet",
        mdr_cli::VERSION
    );
}
