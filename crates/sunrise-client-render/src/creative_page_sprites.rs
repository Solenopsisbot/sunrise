//! The creative screen's page arrows: a 10x12 button per direction and state.

use crate::hud::Rect;

/// Fabric API's 256x256 sheet of the same arrows, used over Sunrise's art when the resources have it.
pub const FABRIC_SHEET: &str = "fabric:gui/creative_buttons";
const SIZE: [u32; 2] = [10, 12];

macro_rules! art {
    ($name:literal, $cell:expr) => {
        (
            concat!("sunrise:gui/", $name),
            include_bytes!(concat!(
                "../../sunrise-client/assets/sunrise/textures/gui/",
                $name,
                ".png"
            )),
            $cell,
        )
    };
}

/// Each arrow's name, its art, and its corner in [`FABRIC_SHEET`].
const SPRITES: [(&str, &[u8], [u32; 2]); 6] = [
    art!("creative_page_previous", [0, 0]),
    art!("creative_page_previous_highlighted", [20, 0]),
    art!("creative_page_previous_disabled", [0, 12]),
    art!("creative_page_next", [10, 0]),
    art!("creative_page_next_highlighted", [30, 0]),
    art!("creative_page_next_disabled", [10, 12]),
];

/// The arrows as the HUD atlas takes images.
pub fn images() -> impl Iterator<Item = (String, u32, u32, Vec<u8>)> {
    SPRITES.iter().map(|(name, png, _)| {
        let (width, height, rgba) = crate::hud::decode_bytes(png).expect("a page arrow is PNG");
        ((*name).to_owned(), width, height, rgba)
    })
}

/// The arrows' cells of [`FABRIC_SHEET`] packed at `sheet`, whatever its resolution.
pub fn sheet_cells(sheet: Rect) -> impl Iterator<Item = (String, Rect)> {
    let (du, dv) = ((sheet.u1 - sheet.u0) / 256.0, (sheet.v1 - sheet.v0) / 256.0);
    let [w, h] = SIZE;
    SPRITES.iter().map(move |&(name, _, [u, v])| {
        let cell = Rect {
            u0: sheet.u0 + u as f32 * du,
            v0: sheet.v0 + v as f32 * dv,
            u1: sheet.u0 + (u + w) as f32 * du,
            v1: sheet.v0 + (v + h) as f32 * dv,
            w,
            h,
        };
        (name.to_owned(), cell)
    })
}
