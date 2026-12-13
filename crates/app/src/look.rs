//! The app's colours and fonts, and how a sender looks: initials over a tint their address picks.

use gpui_kit::{Rgba, rgb};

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
