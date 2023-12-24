use clap::Parser;

#[derive(Parser, Debug)]
#[command(author, version)]
/// A Perl coverage utility that aims to be faster and more accurate when running a massive test set than the current Perl coverage meta.
pub struct Opts {
    /// Supply a specific test, path containing tests, or a glob representing tests you want run. By default, the tests will be recursively run and coverage will be collected.
    pub test_or_path_or_glob: String,
}
