//! Prints what `find` offers for an address: `cargo run -p pmail-autoconfig --example find -- someone@example.com`.
//! The password, when the account needs one (Exchange Autodiscover), comes from `PMAIL_PASSWORD`.

use std::time::Instant;

fn main() {
    let Some(email) = std::env::args().nth(1) else {
        eprintln!("uso: find <endereço>");
        std::process::exit(2);
    };
    let password = std::env::var("PMAIL_PASSWORD").unwrap_or_default();
    let start = Instant::now();
    let found = pmail_autoconfig::find(&email, &password);
    println!("{found:#?}");
    println!("{:.1} s", start.elapsed().as_secs_f64());
}
