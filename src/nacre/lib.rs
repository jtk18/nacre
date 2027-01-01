//! nacre: a fast, Devel::Cover-compatible Perl coverage collator.
//!
//! Devel::Cover does the collection (its XS runops hook records counts while
//! tests run); nacre reads the resulting `cover_db`, merges runs and produces
//! the same summaries and reports as `cover`, much faster.

pub mod cover;
pub mod dist;
pub mod perlfmt;
pub mod report;
pub mod rules;
pub mod signals;
pub mod test_runner;
