//! The app's colours and fonts, and how a sender looks: initials over a tint their address picks.

use gpui_kit::{
    BoxShadow, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Rgba, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, hsla, linear_color_stop, linear_gradient,
    point, px, rgb, rgba,
};

use crate::icons::icon;

/// The interface font, embedded in the binary.
pub const TEXT: &str = "Rubik";
/// Numbers, times and counts.
pub const MONO: &str = "JetBrains Mono";

/// The fonts the app embeds, as static weights: GPUI draws a variable font only at its default instance.
pub const FONTS: [&[u8]; 4] = [
    include_bytes!("../../../assets/fonts/Rubik-Regular.ttf"),
    include_bytes!("../../../assets/fonts/Rubik-Medium.ttf"),
    include_bytes!("../../../assets/fonts/Rubik-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf"),
];

// Colours as 0xRRGGBB, for gpui's `rgb`.
pub const BLUE: u32 = 0x2f6bff;
pub const GOLD: u32 = 0xe3a21a;
pub const ORANGE: u32 = 0xf97316;
pub const MUTED: u32 = 0x7c8798;
pub const INK: u32 = 0x141b2b;
/// The action icons' stroke.
pub const SLATE: u32 = 0x334155;

/// Top and bottom of an avatar's gradient.
const TINTS: [(u32, u32); 8] = [
    (0x5ab0ff, 0x2f6bff),
    (0x38bdf8, 0x0369a1),
    (0x34d399, 0x0f9f78),
    (0xff8a65, 0xe8505b),
    (0xfb923c, 0xea580c),
    (0x2dd4bf, 0x0d9488),
    (0xf472b6, 0xdb2777),
    (0x64748b, 0x1e293b),
];

/// The dot beside an account in the sidebar.
#[must_use]
pub const fn account_dot(account: &str) -> u32 {
    match account.as_bytes() {
        b"Pessoal" => 0xea4335,
        b"Projetos" => 0x14b8a6,
        _ => BLUE,
    }
}

/// The first letter of the first two words, upper case: "Banco Exemplo" is "BE", "GitHub" is "G".
#[must_use]
pub fn initials(name: &str) -> String {
    name.split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

/// The avatar gradient a sender's address hashes to, the same on every run and platform.
#[must_use]
pub fn tint(address: &str) -> (Rgba, Rgba) {
    let (from, to) = TINTS[fnv1a(address) as usize % TINTS.len()];
    (rgb(from), rgb(to))
}

/// 32-bit FNV-1a: stable across runs and platforms, unlike the standard library's hasher.
fn fnv1a(text: &str) -> u32 {
    text.bytes()
        .fold(0x811c_9dc5, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// A shadow from CSS's `x y blur spread rgba(...)`.
#[must_use]
pub fn shadow(y: f32, blur: f32, spread: f32, color: u32) -> BoxShadow {
    BoxShadow {
        color: Hsla::from(rgba(color)),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

/// The accent gradient of a selected row, an active pill and the send button.
#[must_use]
pub fn accent(element: Div) -> Div {
    element.bg(linear_gradient(
        180.,
        linear_color_stop(rgb(0x3b7bff), 0.),
        linear_color_stop(rgb(0x2563eb), 1.),
    ))
}

/// A glass capsule holding action buttons.
#[must_use]
pub fn capsule() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(4.))
        .rounded_full()
        .bg(rgba(0xffffffe0))
        .border_1()
        .border_color(rgba(0x1428501a))
        .shadow(vec![shadow(2., 8., -2., 0x14285a2e)])
}

/// A capsule's round button: an icon, its tooltip, and a light ring under the pointer.
#[must_use]
pub fn capsule_button(
    id: &'static str,
    name: &'static str,
    tip: &'static str,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>> {
    capsule_button_in(id, name, tip, SLATE)
}

/// [`capsule_button`] with its icon in `ink`.
#[must_use]
pub fn capsule_button_in(
    id: &'static str,
    name: &'static str,
    tip: &'static str,
    ink: u32,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>> {
    div()
        .id(id)
        .test_support()
        .aria_label(tip)
        .flex()
        .items_center()
        .justify_center()
        .w(px(32.))
        .h(px(28.))
        .rounded_full()
        .cursor_pointer()
        .hover(|b| b.bg(rgba(0x2f6bff1a)))
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx))
        .child(icon(name, ink, 16.))
}

/// A section's small grey heading.
#[must_use]
pub fn heading(title: &'static str) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(MUTED))
        .child(title)
}

/// A round avatar: the initials over the gradient the address picks.
#[must_use]
pub fn avatar(name: &str, address: &str, size: f32) -> impl IntoElement {
    let (from, to) = tint(address);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded_full()
        .bg(linear_gradient(
            135.,
            linear_color_stop(from, 0.),
            linear_color_stop(to, 1.),
        ))
        .text_size(px(size * 0.38))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0xffffff))
        .child(initials(name))
}

/// A transparent white, for glass over the background.
#[must_use]
pub fn white(alpha: f32) -> Hsla {
    hsla(0., 0., 1., alpha)
}

/// A quiet pill button with a label: Cancelar, Testar conexão.
#[must_use]
pub fn plain_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>> {
    let (id, label) = (id.into(), label.into());
    div()
        .id(id)
        .test_support()
        .aria_label(label.clone())
        .flex()
        .items_center()
        .px(px(14.))
        .h(px(32.))
        .rounded_full()
        .bg(rgba(0x1428500f))
        .text_size(px(13.))
        .text_color(rgb(SLATE))
        .cursor_pointer()
        .hover(|b| b.bg(rgba(0x1428501a)))
        .child(label)
}

/// The blue pill of the default action: Enviar, Excluir, Salvar.
#[must_use]
pub fn accent_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>> {
    let (id, label) = (id.into(), label.into());
    div()
        .id(id)
        .test_support()
        .aria_label(label.clone())
        .flex()
        .items_center()
        .px(px(16.))
        .h(px(32.))
        .rounded_full()
        .bg(linear_gradient(
            180.,
            linear_color_stop(rgb(0x3b7bff), 0.),
            linear_color_stop(rgb(0x2563eb), 1.),
        ))
        .shadow(vec![shadow(6., 14., -6., 0x2563ebb3)])
        .text_size(px(13.))
        .text_color(rgb(0xffffff))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .child(label)
}

/// A floating white menu: a folder's actions, the folders to move a message to.
#[must_use]
pub fn menu(id: impl Into<SharedString>) -> gpui_kit::Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .flex_col()
        .min_w(px(190.))
        .p(px(5.))
        .rounded(px(12.))
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgba(0x1428501a))
        .shadow(vec![shadow(10., 30., -8., 0x1e3c8259)])
        .occlude()
}

/// One of a [`menu`]'s rows.
#[must_use]
pub fn menu_item(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<Div>> {
    let (id, label) = (id.into(), label.into());
    div()
        .id(id)
        .test_support()
        .aria_label(label.clone())
        .px(px(10.))
        .py(px(6.))
        .rounded(px(7.))
        .text_size(px(13.))
        .cursor_pointer()
        .hover(|b| b.bg(rgba(0x2f6bff1a)))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_take_the_first_letter_of_the_first_two_words() {
        assert_eq!(initials("This Week in Rust"), "TW");
    }

    #[test]
    fn initials_upper_case_a_single_word() {
        assert_eq!(initials("mãe"), "M");
    }

    #[test]
    fn fnv1a_matches_the_published_test_vectors() {
        assert_eq!(
            [fnv1a(""), fnv1a("a"), fnv1a("foobar")],
            [0x811c_9dc5, 0xe40c_292c, 0xbf9c_f968]
        );
    }

    #[test]
    fn a_sender_gets_the_tint_its_address_hashes_to() {
        assert_eq!(tint("marina@estudiocosta.com.br"), (rgb(0x38bdf8), rgb(0x0369a1)));
    }
}
