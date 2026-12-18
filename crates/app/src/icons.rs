//! The app's hand-drawn stroke icons (a 24 grid, from `assets/icons`), embedded, and gpui-kit's own assets.

use std::borrow::Cow;

use gpui_kit::{AssetSource, IntoElement, SharedString, Styled as _, px, svg};

/// Every icon by name, as `icon` and the asset paths (`pmail/<name>.svg`) call it.
const ICONS: &[(&str, &[u8])] = &[
    ("aligncenter", include_bytes!("../../../assets/icons/aligncenter.svg")),
    ("alignend", include_bytes!("../../../assets/icons/alignend.svg")),
    ("alignstart", include_bytes!("../../../assets/icons/alignstart.svg")),
    ("archive", include_bytes!("../../../assets/icons/archive.svg")),
    ("bell", include_bytes!("../../../assets/icons/bell.svg")),
    ("bullets", include_bytes!("../../../assets/icons/bullets.svg")),
    ("calendar", include_bytes!("../../../assets/icons/calendar.svg")),
    ("cart", include_bytes!("../../../assets/icons/cart.svg")),
    ("check", include_bytes!("../../../assets/icons/check.svg")),
    ("chevron", include_bytes!("../../../assets/icons/chevron.svg")),
    ("clip", include_bytes!("../../../assets/icons/clip.svg")),
    ("clock", include_bytes!("../../../assets/icons/clock.svg")),
    ("close", include_bytes!("../../../assets/icons/close.svg")),
    ("compose", include_bytes!("../../../assets/icons/compose.svg")),
    ("contacts", include_bytes!("../../../assets/icons/contacts.svg")),
    ("doc", include_bytes!("../../../assets/icons/doc.svg")),
    ("download", include_bytes!("../../../assets/icons/download.svg")),
    ("draft", include_bytes!("../../../assets/icons/draft.svg")),
    ("filter", include_bytes!("../../../assets/icons/filter.svg")),
    ("flagfill", include_bytes!("../../../assets/icons/flagfill.svg")),
    ("flag", include_bytes!("../../../assets/icons/flag.svg")),
    ("folder", include_bytes!("../../../assets/icons/folder.svg")),
    ("forward", include_bytes!("../../../assets/icons/forward.svg")),
    ("gear", include_bytes!("../../../assets/icons/gear.svg")),
    ("group", include_bytes!("../../../assets/icons/group.svg")),
    ("history", include_bytes!("../../../assets/icons/history.svg")),
    ("inbox", include_bytes!("../../../assets/icons/inbox.svg")),
    ("junk", include_bytes!("../../../assets/icons/junk.svg")),
    ("left", include_bytes!("../../../assets/icons/left.svg")),
    ("link", include_bytes!("../../../assets/icons/link.svg")),
    ("mail", include_bytes!("../../../assets/icons/mail.svg")),
    ("megaphone", include_bytes!("../../../assets/icons/megaphone.svg")),
    ("more", include_bytes!("../../../assets/icons/more.svg")),
    ("move", include_bytes!("../../../assets/icons/move.svg")),
    ("news", include_bytes!("../../../assets/icons/news.svg")),
    ("numbers", include_bytes!("../../../assets/icons/numbers.svg")),
    ("person", include_bytes!("../../../assets/icons/person.svg")),
    ("plus", include_bytes!("../../../assets/icons/plus.svg")),
    ("quote", include_bytes!("../../../assets/icons/quote.svg")),
    ("receipt", include_bytes!("../../../assets/icons/receipt.svg")),
    ("replyall", include_bytes!("../../../assets/icons/replyall.svg")),
    ("reply", include_bytes!("../../../assets/icons/reply.svg")),
    ("right", include_bytes!("../../../assets/icons/right.svg")),
    ("search", include_bytes!("../../../assets/icons/search.svg")),
    ("send", include_bytes!("../../../assets/icons/send.svg")),
    ("shield", include_bytes!("../../../assets/icons/shield.svg")),
    ("sparkle", include_bytes!("../../../assets/icons/sparkle.svg")),
    ("starfill", include_bytes!("../../../assets/icons/starfill.svg")),
    ("star", include_bytes!("../../../assets/icons/star.svg")),
    ("trash", include_bytes!("../../../assets/icons/trash.svg")),
];

/// The app's icons under `pmail/`, else gpui-kit's assets.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some(name) = path.strip_prefix("pmail/").and_then(|p| p.strip_suffix(".svg")) {
            return Ok(ICONS
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, bytes)| Cow::Borrowed(*bytes)));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

/// A stroke icon `size` pixels square, drawn in `ink` (0xRRGGBB).
#[must_use]
pub fn icon(name: &str, ink: u32, size: f32) -> impl IntoElement {
    svg()
        .path(path(name))
        .size(px(size))
        .flex_none()
        .text_color(gpui_kit::rgb(ink))
}

fn path(name: &str) -> SharedString {
    format!("pmail/{name}.svg").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_loads_by_its_path() {
        let missing: Vec<&str> = ICONS
            .iter()
            .map(|(n, _)| *n)
            .filter(|n| Assets.load(&path(n)).ok().flatten().is_none())
            .collect();

        assert!(missing.is_empty(), "{missing:?}");
    }
}
