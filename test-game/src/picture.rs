use rewind_core::frame_pattern::{CELLS, ROW_HEIGHT, cells};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB};

pub const WHITE: [f32; 4] = [1.0; 4];
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.1, 0.3, 0.7, 1.0];

pub struct Picture {
    pub background: [f32; 4],
    pub row: RECT,
    pub row_colour: [f32; 4],
    pub white: Vec<RECT>,
}

pub fn picture(number: u32, (width, height): (u32, u32), format: DXGI_FORMAT) -> Picture {
    let (width, height) = (width as i32, height as i32);
    let top = height - ROW_HEIGHT as i32;
    let edge = |cell: usize| cell as i32 * width / CELLS as i32;
    let white = cells(number)
        .into_iter()
        .enumerate()
        .filter(|(_, white)| *white)
        .map(|(cell, _)| RECT { left: edge(cell), top, right: edge(cell + 1), bottom: height })
        .collect();
    let is_linear = format == DXGI_FORMAT_B8G8R8A8_UNORM_SRGB;
    Picture {
        background: if is_linear { BLUE.map(to_linear) } else { BLUE },
        row: RECT { left: 0, top, right: width, bottom: height },
        row_colour: BLACK,
        white,
    }
}

fn to_linear(value: f32) -> f32 {
    ((value + 0.055) / 1.055).powf(2.4)
}
