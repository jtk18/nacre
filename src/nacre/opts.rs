use clap::Parser;

use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(author, version)]
/// A Perl test runner and coverage utility.
pub struct Opts {
    /// Supply the tests to run
    pub tests: Vec<PathBuf>,
    /// The number of jobs to run concurrently. Default is number of cpus.
    #[arg(short, long, default_value_t = num_cpus::get())]
    pub jobs: usize,
}
