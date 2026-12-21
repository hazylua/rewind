use crate::settings::OutputScale;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub size: Size,
}

/// Which part of the captured picture goes where in the encoded one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub source: Rect,
    pub target: Rect,
}

/// The encoded size for a captured size. Both sides are even, which 4:2:0
/// video requires, and at least 2.
pub fn encoded_size(captured: Size, scale: OutputScale) -> Size {
    let scaled = |side: u32| (u64::from(side) * u64::from(scale.percent()) / 100) as u32;
    Size { width: even(scaled(captured.width)), height: even(scaled(captured.height)) }
}

/// Fits a captured picture into a fixed encoded size, keeping its proportions
/// and centring it. A source at most one pixel larger per side is cropped
/// instead of scaled: scaling an odd-sized window by one pixel blurs all of it.
pub fn place(captured: Size, encoded: Size) -> Placement {
    let one_pixel_over = |from: u32, to: u32| from == to || from == to + 1;
    if one_pixel_over(captured.width, encoded.width)
        && one_pixel_over(captured.height, encoded.height)
    {
        let whole = Rect { x: 0, y: 0, size: encoded };
        return Placement { source: whole, target: whole };
    }

    let [from_width, from_height, to_width, to_height] =
        [captured.width, captured.height, encoded.width, encoded.height].map(u64::from);
    let size = if from_width * to_height >= to_width * from_height {
        Size { width: encoded.width, height: even((from_height * to_width / from_width) as u32) }
    } else {
        Size { width: even((from_width * to_height / from_height) as u32), height: encoded.height }
    };
    // Even offsets keep the picture on the half-resolution colour grid.
    let offset = |outer: u32, inner: u32| (outer - inner) / 2 / 2 * 2;
    Placement {
        source: Rect { x: 0, y: 0, size: captured },
        target: Rect {
            x: offset(encoded.width, size.width),
            y: offset(encoded.height, size.height),
            size,
        },
    }
}

fn even(side: u32) -> u32 {
    (side / 2 * 2).max(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: u32, height: u32) -> Size {
        Size { width, height }
    }

    #[test]
    fn encoded_size_is_even_and_scaled() {
        assert_eq!(encoded_size(size(1283, 721), OutputScale::Full), size(1282, 720));
        assert_eq!(encoded_size(size(1920, 1080), OutputScale::Half), size(960, 540));
        assert_eq!(encoded_size(size(1, 1), OutputScale::Half), size(2, 2));
    }

    #[test]
    fn same_size_covers_the_whole_picture() {
        let placement = place(size(1920, 1080), size(1920, 1080));
        assert_eq!(placement.source, placement.target);
        assert_eq!(placement.target, Rect { x: 0, y: 0, size: size(1920, 1080) });
    }

    #[test]
    fn crops_an_odd_window_instead_of_scaling_it() {
        let placement = place(size(1283, 721), size(1282, 720));
        assert_eq!(placement.source.size, size(1282, 720));
        assert_eq!(placement.target.size, size(1282, 720));
    }

    #[test]
    fn letterboxes_a_wider_picture() {
        let placement = place(size(2560, 1080), size(1920, 1080));
        assert_eq!(placement.target, Rect { x: 0, y: 134, size: size(1920, 810) });
        assert_eq!(placement.source.size, size(2560, 1080));
    }

    #[test]
    fn pillarboxes_a_taller_picture() {
        let placement = place(size(800, 1200), size(1920, 1080));
        assert_eq!(placement.target, Rect { x: 600, y: 0, size: size(720, 1080) });
    }

    #[test]
    fn target_stays_inside_for_extreme_shapes() {
        for captured in [size(1, 5000), size(5000, 1), size(3, 3), size(1921, 1083)] {
            let encoded = size(1280, 720);
            let target = place(captured, encoded).target;
            assert!(target.x + target.size.width <= encoded.width, "{captured:?}");
            assert!(target.y + target.size.height <= encoded.height, "{captured:?}");
        }
    }
}
