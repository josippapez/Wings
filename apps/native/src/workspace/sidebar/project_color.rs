//! Each project's color: it lights the current project's card in the sidebar and marks the project's rows and its
//! agents, so you can tell at a glance which project you're in. The project list keeps which color a project has
//! (`Space::color`); a folder it doesn't list yet takes one from its path.

use std::path::Path;

use gpui::{Div, FontWeight, ParentElement, Styled, div, px, rgb};
use wings_spaces::spaces::COLORS;

use crate::workspace::Workspace;

/// Blue, violet, amber, teal, rose, green, orange and cyan: alike in lightness, so none shouts, and light enough for
/// dark letters on a tile.
const PALETTE: [u32; COLORS as usize] = [0x8fb4ff, 0xb79cf2, 0xe3b25f, 0x63c7b8, 0xf08fa8, 0x8fd18a, 0xf2a36b, 0x6cc4e8];

/// The letters on a tile.
const TILE_INK: u32 = 0x141217;

/// The color at `index` in the palette, or one picked by `path` when there is none.
pub(in crate::workspace) fn color(index: Option<u8>, path: &Path) -> u32 {
    let index = index.unwrap_or_else(|| {
        // FNV-1a: the same folder gets the same color on every run.
        let hash = path.as_os_str().as_encoded_bytes().iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
        (hash % u64::from(COLORS)) as u8
    });
    PALETTE[usize::from(index % COLORS)]
}

/// A `size` point square in `color` with the first letter or digit of `name` on it.
pub(in crate::workspace) fn tile(name: &str, color: u32, size: f32) -> Div {
    let letter = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px((size * 0.27).round()))
        .bg(rgb(color))
        .text_color(rgb(TILE_INK))
        .text_size(px((size * 0.58).round()))
        .line_height(px(size))
        .font_weight(FontWeight::BOLD)
        .child(letter)
}

impl Workspace {
    /// The color of the project `path` is in: a worktree has its project's, a home its own.
    pub(in crate::workspace) fn project_color(&self, path: &Path) -> u32 {
        let root = self.projects.iter().position(|entry| entry.path == path).map(|at| {
            let top = (0..=at).rev().find(|&at| !self.projects[at].child).unwrap_or(at);
            &self.projects[top]
        });
        match (root, self.homes.iter().find(|home| home.path == path)) {
            (Some(entry), _) => color(entry.color, &entry.path),
            (None, Some(home)) => color(home.color, &home.path),
            (None, None) => color(None, path),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listed_color_wins_and_an_unlisted_folder_keeps_the_same_one() {
        assert_eq!(color(Some(3), Path::new("/a")), PALETTE[3]);
        assert_eq!(color(Some(3 + COLORS), Path::new("/a")), PALETTE[3]);
        let unlisted = color(None, Path::new("/code/wings"));
        assert_eq!(unlisted, color(None, Path::new("/code/wings")));
        assert!(PALETTE.contains(&unlisted));
    }
}
