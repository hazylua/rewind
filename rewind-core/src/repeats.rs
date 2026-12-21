//! Which frames of a clip are repeats, as text for the file's metadata. A video
//! file has no place of its own for that.

/// One hexadecimal digit for every four frames.
pub fn to_text(repeats: &[bool]) -> String {
    let digit = |frames: &[bool]| {
        let bit = |(position, repeat): (usize, &bool)| u32::from(*repeat) << position;
        frames.iter().enumerate().map(bit).sum::<u32>()
    };
    repeats.chunks(4).filter_map(|frames| char::from_digit(digit(frames), 16)).collect()
}

/// The opposite, for a clip of `frames` frames. `None` if the text is for another
/// number of frames, as after someone has cut the file.
pub fn from_text(text: &str, frames: usize) -> Option<Vec<bool>> {
    if text.chars().count() != frames.div_ceil(4) {
        return None;
    }
    let digits: Option<Vec<u32>> = text.chars().map(|digit| digit.to_digit(16)).collect();
    let digits = digits?;
    Some((0..frames).map(|frame| digits[frame / 4] >> (frame % 4) & 1 == 1).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_it_wrote() {
        for length in [0, 1, 3, 4, 5, 8, 1001] {
            let repeats: Vec<bool> = (0..length).map(|n| n % 3 == 1 || n % 7 == 0).collect();
            assert_eq!(from_text(&to_text(&repeats), length), Some(repeats), "{length}");
        }
    }

    #[test]
    fn refuses_text_that_belongs_to_something_else() {
        assert_eq!(from_text("f", 5), None);
        assert_eq!(from_text("x", 4), None);
        assert_eq!(from_text("", 4), None);
    }
}
