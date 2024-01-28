mod cover;
mod opts;
mod test_runner;

use opts::Opts;

use clap::Parser;

fn main() {
    let opts = Opts::parse();
}
