//! The machine-readable frame number `framecounter` draws: a row of black and
//! white cells across the bottom of its window. Each bit is drawn twice, once
//! inverted, so a damaged or half-updated row reads as nothing, not as a wrong
//! number.

/// `framecounter --click` clicks with every frame whose number is a multiple of this.
pub const CLICK_FRAMES: u32 = 60;
pub const CLICK_HERTZ: f32 = 2000.0;
pub const CLICK_SECONDS: f32 = 0.01;

const BITS: usize = 20;
pub const CELLS: usize = BITS * 2;
pub const MAX_NUMBER: u32 = (1 << BITS) - 1;

/// Height of the row in points. Readers sample `SAMPLE_HEIGHT` pixels above the
/// bottom edge, inside the row at any display scale from 100 %.
pub const ROW_HEIGHT: f32 = 48.0;
pub const SAMPLE_HEIGHT: u32 = 20;

/// Whether each cell is white, left to right. Numbers wrap after `MAX_NUMBER`.
pub fn cells(number: u32) -> [bool; CELLS] {
    std::array::from_fn(|cell| {
        let bit = number >> (BITS - 1 - cell % BITS) & 1 == 1;
        if cell < BITS { bit } else { !bit }
    })
}

/// Reads the number from one row of luma samples as wide as the window.
/// Returns `None` when the row doesn't hold a valid pattern.
pub fn read(row: &[u8]) -> Option<u32> {
    if row.len() < CELLS * 4 {
        return None;
    }
    let white = |cell: usize| {
        let luma = row[(cell * 2 + 1) * row.len() / (CELLS * 2)];
        match luma {
            0..=90 => Some(false),
            160..=255 => Some(true),
            _ => None,
        }
    };
    (0..BITS).try_fold(0, |number, cell| {
        let bit = white(cell)?;
        (white(cell + BITS)? != bit).then_some(number << 1 | u32::from(bit))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(number: u32, width: usize) -> Vec<u8> {
        let cells = cells(number);
        (0..width).map(|x| if cells[x * CELLS / width] { 235 } else { 16 }).collect()
    }

    #[test]
    fn reads_back_what_was_drawn() {
        for number in [0, 1, 2, 3599, 0b1010_1010, MAX_NUMBER] {
            for width in [160, 641, 800, 1919] {
                assert_eq!(read(&draw(number, width)), Some(number), "{number} at {width}");
            }
        }
    }

    #[test]
    fn tolerates_a_window_border() {
        let mut row = vec![128; 2];
        row.extend(draw(1234, 800));
        row.extend([128; 2]);
        assert_eq!(read(&row), Some(1234));
    }

    #[test]
    fn rejects_rows_without_a_pattern() {
        assert_eq!(read(&[]), None);
        assert_eq!(read(&[16; 800]), None);
        assert_eq!(read(&[235; 800]), None);
        assert_eq!(read(&[128; 800]), None);
    }

    #[test]
    fn rejects_a_mix_of_two_numbers() {
        let mut row = draw(7, 800);
        row[400..].copy_from_slice(&draw(8, 800)[400..]);
        assert_eq!(read(&row), None);
    }
}
