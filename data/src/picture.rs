//! The `picture(path, type)` source: a pasted or dropped image file, read through app storage and handed back as a
//! `data:` URL the compose canvas decodes. Only the types the canvas decodes are read; anything else is `""`.

use exact_data::storage;
use exact_runner::{Answer, Outcome, Request};
use serde_json::json;

/// The image types the compose canvas decodes.
const TYPES: [&str; 2] = ["image/png", "image/jpeg"];

/// The storage request that reads `path`, or `None` when there is nothing to read.
pub fn request(path: &str, kind: &str) -> Option<Request> {
    (!path.is_empty() && TYPES.contains(&kind)).then(|| storage::request("fs.readFile", json!({ "path": path })))
}

/// The `data:` URL of what storage read, or `""` when the read failed.
pub fn data_url(kind: &str, outcome: Outcome) -> String {
    storage::response(outcome)
        .ok()
        .and_then(|reply| {
            reply["base64"]
                .as_str()
                .map(|base64| format!("data:{kind};base64,{base64}"))
        })
        .unwrap_or_default()
}

/// An answer with nothing to show.
pub fn none() -> Answer {
    Answer::Now("".into())
}
