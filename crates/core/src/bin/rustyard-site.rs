//! Writes the website (rustyard.store) from the registry index: a searchable
//! front page, a page per application and a page per program it can replace.
//! The text on them is put together from the registry's facts, so people who
//! search for "Chrome alternative in Rust" get a true answer that stays current.
//! Plain files, so any static host can serve them.
//!
//!   rustyard-site <index.json> <out-dir>

#[path = "rustyard-site/about.rs"]
mod about;
#[path = "rustyard-site/alternatives.rs"]
mod alternatives;
#[path = "rustyard-site/app_page.rs"]
mod app_page;
#[path = "rustyard-site/cards.rs"]
mod cards;
#[path = "rustyard-site/data_files.rs"]
mod data_files;
#[path = "rustyard-site/downloads.rs"]
mod downloads;
#[path = "rustyard-site/generate.rs"]
mod generate;
#[path = "rustyard-site/get_page.rs"]
mod get_page;
#[path = "rustyard-site/home.rs"]
mod home;
#[path = "rustyard-site/layout.rs"]
mod layout;
#[path = "rustyard-site/people.rs"]
mod people;
#[path = "rustyard-site/pictures.rs"]
mod pictures;
#[path = "rustyard-site/rustyard.rs"]
mod rustyard;
#[path = "rustyard-site/shelves.rs"]
mod shelves;
#[path = "rustyard-site/star_chart.rs"]
mod star_chart;
#[path = "rustyard-site/static_files.rs"]
mod static_files;
#[cfg(test)]
#[path = "rustyard-site/test_support.rs"]
mod test_support;
#[path = "rustyard-site/text.rs"]
mod text;

use generate::build;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (index, out, web) = match args.as_slice() {
        [index, out] => (index, out, None),
        [index, out, web] => (index, out, Some(Path::new(web))),
        _ => {
            eprintln!("usage: rustyard-site <index.json> <out-dir> [<site-web package dir>]");
            return ExitCode::FAILURE;
        }
    };
    match build(Path::new(index), Path::new(out), web) {
        Ok(n) => {
            println!("wrote {n} pages to {out}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
