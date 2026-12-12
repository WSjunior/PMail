//! PMail's data: what `app.contract`'s sources answer. For now the inbox is a fixed sample; IMAP comes with the
//! spike (issue #1). Guide: Exact's docs/reference.md, "Rust data sources".

use exact_runner::{DataError, DataSource, Value};

// Generated from app.contract's shapes; `allow` rather than `expect`, because which lints fire depends on the
// shapes and an unfulfilled `expect` is itself a warning.
#[allow(dead_code, clippy::all, clippy::pedantic)]
mod shapes {
    include!(concat!(env!("OUT_DIR"), "/shapes.rs"));
}
mod sample;
mod view;

use shapes::ContractValue;

/// The app's data source.
#[derive(Default)]
pub struct PMail;

impl DataSource for PMail {
    fn query(&mut self, source: &str, args: &[Value]) -> Result<Value, DataError> {
        if !matches!(source, "inbox" | "groups") {
            return Err(DataError::UnknownSource(source.into()));
        }
        if !args.is_empty() {
            return Err(DataError::BadArguments(source.into()));
        }
        let inbox = sample::inbox();
        Ok(if source == "inbox" {
            view::messages(&inbox).to_value()
        } else {
            view::groups(&sample::groups(), &inbox).to_value()
        })
    }
}
