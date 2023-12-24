use clap::Parser;

#[derive(Parser, Debug)]
#[command(author, version)]
/// A Perl coverage utility that aims to be faster and more accurate when running a massive test set than the current Perl coverage meta.
pub struct Opts {
    /// Supply a specific test, path containing tests, or a glob representing tests you want run. By default, the tests will be recursively run and coverage will be collected.
    pub test_or_path_or_glob: String,
    /// The number of jobs to run concurrently. Default is number of cpus.
    #[arg(short, long, default_value_t = num_cpus::get())]
    pub jobs: usize,
    /// Include the coverage for all Perl modules exercised by the tests run.
    /// The default is to only include the File Under Test (FUT) or Subject Under Test (SUT) of each test.
    #[arg(short, long, default_value = "false")]
    pub all_files: bool,
}
