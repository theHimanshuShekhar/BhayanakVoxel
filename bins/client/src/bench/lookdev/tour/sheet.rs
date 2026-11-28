//! The tour's contact sheet (#288): `tour.png`, a row for each shot with its name and what its
//! search found on the left and its image on the right, drawn with a 5 x 7 pixel font so that the
//! sheet needs nothing but the PNG writer the bench already has.

use render::Image;

/// The glyphs of ASCII 32 to 126, five columns each, the top row of the glyph in bit 0: letters
/// stand on row 6, and the tails of g, j, p, q and y are in row 7.
#[rustfmt::skip]
const FONT: [[u8; 5]; 95] = [
    [0x00, 0x00, 0x00, 0x00, 0x00], [0x00, 0x00, 0x5F, 0x00, 0x00], [0x00, 0x07, 0x00, 0x07, 0x00],
    [0x14, 0x7F, 0x14, 0x7F, 0x14], [0x24, 0x2A, 0x7F, 0x2A, 0x12], [0x23, 0x13, 0x08, 0x64, 0x62],
    [0x36, 0x49, 0x56, 0x20, 0x50], [0x00, 0x05, 0x03, 0x00, 0x00], [0x00, 0x1C, 0x22, 0x41, 0x00],
    [0x00, 0x41, 0x22, 0x1C, 0x00], [0x14, 0x08, 0x3E, 0x08, 0x14], [0x08, 0x08, 0x3E, 0x08, 0x08],
    [0x00, 0x50, 0x30, 0x00, 0x00], [0x08, 0x08, 0x08, 0x08, 0x08], [0x00, 0x60, 0x60, 0x00, 0x00],
    [0x20, 0x10, 0x08, 0x04, 0x02], [0x3E, 0x51, 0x49, 0x45, 0x3E], [0x00, 0x42, 0x7F, 0x40, 0x00],
    [0x42, 0x61, 0x51, 0x49, 0x46], [0x21, 0x41, 0x45, 0x4B, 0x31], [0x18, 0x14, 0x12, 0x7F, 0x10],
    [0x27, 0x45, 0x45, 0x45, 0x39], [0x3C, 0x4A, 0x49, 0x49, 0x30], [0x01, 0x71, 0x09, 0x05, 0x03],
    [0x36, 0x49, 0x49, 0x49, 0x36], [0x06, 0x49, 0x49, 0x29, 0x1E], [0x00, 0x36, 0x36, 0x00, 0x00],
    [0x00, 0x56, 0x36, 0x00, 0x00], [0x08, 0x14, 0x22, 0x41, 0x00], [0x14, 0x14, 0x14, 0x14, 0x14],
    [0x00, 0x41, 0x22, 0x14, 0x08], [0x02, 0x01, 0x51, 0x09, 0x06], [0x32, 0x49, 0x79, 0x41, 0x3E],
    [0x7E, 0x11, 0x11, 0x11, 0x7E], [0x7F, 0x49, 0x49, 0x49, 0x36], [0x3E, 0x41, 0x41, 0x41, 0x22],
    [0x7F, 0x41, 0x41, 0x22, 0x1C], [0x7F, 0x49, 0x49, 0x49, 0x41], [0x7F, 0x09, 0x09, 0x09, 0x01],
    [0x3E, 0x41, 0x49, 0x49, 0x7A], [0x7F, 0x08, 0x08, 0x08, 0x7F], [0x00, 0x41, 0x7F, 0x41, 0x00],
    [0x20, 0x40, 0x41, 0x3F, 0x01], [0x7F, 0x08, 0x14, 0x22, 0x41], [0x7F, 0x40, 0x40, 0x40, 0x40],
    [0x7F, 0x02, 0x0C, 0x02, 0x7F], [0x7F, 0x04, 0x08, 0x10, 0x7F], [0x3E, 0x41, 0x41, 0x41, 0x3E],
    [0x7F, 0x09, 0x09, 0x09, 0x06], [0x3E, 0x41, 0x51, 0x21, 0x5E], [0x7F, 0x09, 0x19, 0x29, 0x46],
    [0x46, 0x49, 0x49, 0x49, 0x31], [0x01, 0x01, 0x7F, 0x01, 0x01], [0x3F, 0x40, 0x40, 0x40, 0x3F],
    [0x1F, 0x20, 0x40, 0x20, 0x1F], [0x3F, 0x40, 0x38, 0x40, 0x3F], [0x63, 0x14, 0x08, 0x14, 0x63],
    [0x07, 0x08, 0x70, 0x08, 0x07], [0x61, 0x51, 0x49, 0x45, 0x43], [0x00, 0x7F, 0x41, 0x41, 0x00],
    [0x02, 0x04, 0x08, 0x10, 0x20], [0x00, 0x41, 0x41, 0x7F, 0x00], [0x04, 0x02, 0x01, 0x02, 0x04],
    [0x40, 0x40, 0x40, 0x40, 0x40], [0x00, 0x01, 0x02, 0x04, 0x00], [0x20, 0x54, 0x54, 0x54, 0x78],
    [0x7F, 0x48, 0x44, 0x44, 0x38], [0x38, 0x44, 0x44, 0x44, 0x20], [0x38, 0x44, 0x44, 0x48, 0x7F],
    [0x38, 0x54, 0x54, 0x54, 0x18], [0x08, 0x7E, 0x09, 0x01, 0x02], [0x18, 0xA4, 0xA4, 0xA4, 0x7C],
    [0x7F, 0x08, 0x04, 0x04, 0x78], [0x00, 0x44, 0x7D, 0x40, 0x00], [0x40, 0x80, 0x84, 0x7D, 0x00],
    [0x7F, 0x10, 0x28, 0x44, 0x00], [0x00, 0x41, 0x7F, 0x40, 0x00], [0x7C, 0x04, 0x18, 0x04, 0x78],
    [0x7C, 0x08, 0x04, 0x04, 0x78], [0x38, 0x44, 0x44, 0x44, 0x38], [0xFC, 0x24, 0x24, 0x24, 0x18],
    [0x18, 0x24, 0x24, 0x24, 0xFC], [0x7C, 0x08, 0x04, 0x04, 0x08], [0x48, 0x54, 0x54, 0x54, 0x20],
    [0x04, 0x3F, 0x44, 0x40, 0x20], [0x3C, 0x40, 0x40, 0x20, 0x7C], [0x1C, 0x20, 0x40, 0x20, 0x1C],
    [0x3C, 0x40, 0x30, 0x40, 0x3C], [0x44, 0x28, 0x10, 0x28, 0x44], [0x0C, 0x50, 0x50, 0x50, 0x3C],
    [0x44, 0x64, 0x54, 0x4C, 0x44], [0x00, 0x08, 0x36, 0x41, 0x00], [0x00, 0x00, 0x7F, 0x00, 0x00],
    [0x00, 0x41, 0x36, 0x08, 0x00], [0x08, 0x08, 0x2A, 0x1C, 0x08],
];

/// Pixels a glyph advances by at scale 1: its five columns and one of space.
const ADVANCE: usize = 6;
/// Pixels a line advances by at scale 1: the glyph's eight rows and three of space.
const LINE: usize = 11;

const BACKGROUND: [u8; 4] = [22, 23, 26, 255];
const TEXT: [u8; 4] = [221, 221, 221, 255];
const HEADING: [u8; 4] = [255, 255, 255, 255];
const MISSING: [u8; 4] = [255, 110, 90, 255];
const RULE: [u8; 4] = [68, 68, 68, 255];

/// A line of the label of a shot, and how it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Heading,
    Text,
    /// A shot whose feature is not there.
    Missing,
}

impl Tone {
    fn colour(self) -> [u8; 4] {
        match self {
            Tone::Heading => HEADING,
            Tone::Text => TEXT,
            Tone::Missing => MISSING,
        }
    }
}

/// One row of the sheet: the lines of the label, and the shot's image if it was rendered.
pub struct Row {
    pub label: Vec<(Tone, String)>,
    pub image: Option<Image>,
}

/// Draws `text` at `(x, y)` (the top left) at `scale` pixels to a font pixel, in `colour`, and
/// returns the width in pixels. Anything but printable ASCII is drawn as a `?`.
pub fn draw_text(
    image: &mut Image,
    x: usize,
    y: usize,
    scale: usize,
    text: &str,
    colour: [u8; 4],
) -> usize {
    let mut pen = x;
    for c in text.chars() {
        let glyph = match c {
            ' '..='~' => FONT[c as usize - 32],
            _ => FONT['?' as usize - 32],
        };
        for (column, bits) in glyph.iter().enumerate() {
            for row in 0..8 {
                if bits >> row & 1 == 1 {
                    fill(
                        image,
                        pen + column * scale,
                        y + row * scale,
                        scale,
                        scale,
                        colour,
                    );
                }
            }
        }
        pen += ADVANCE * scale;
    }
    pen - x
}

fn fill(image: &mut Image, x: usize, y: usize, w: usize, h: usize, colour: [u8; 4]) {
    let width = image.width as usize;
    for row in y..(y + h).min(image.height as usize) {
        for column in x..(x + w).min(width) {
            let at = (row * width + column) * 4;
            image.rgba[at..at + 4].copy_from_slice(&colour);
        }
    }
}

/// `text` cut into lines of at most `columns` characters, at the spaces; a word longer than a line
/// is cut where the line ends.
pub fn wrap(text: &str, columns: usize) -> Vec<String> {
    let columns = columns.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let mut word = word.chars().collect::<Vec<char>>();
        while word.len() > columns {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            lines.push(word.drain(..columns).collect());
        }
        let word: String = word.into_iter().collect();
        let joined = line.chars().count() + usize::from(!line.is_empty()) + word.chars().count();
        if !line.is_empty() && joined > columns {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The image at `1 / factor` of its size, each pixel the mean of a `factor` x `factor` square.
pub fn shrink(image: &Image, factor: usize) -> Image {
    let factor = factor.max(1);
    let (w, h) = (
        image.width as usize / factor,
        image.height as usize / factor,
    );
    let stride = image.width as usize * 4;
    let mut out = Image {
        width: w as u32,
        height: h as u32,
        rgba: vec![0; w * h * 4],
    };
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let sum: usize = (0..factor)
                    .flat_map(|dy| (0..factor).map(move |dx| (dx, dy)))
                    .map(|(dx, dy)| {
                        usize::from(
                            image.rgba[(y * factor + dy) * stride + (x * factor + dx) * 4 + c],
                        )
                    })
                    .sum();
                out.rgba[(y * w + x) * 4 + c] = (sum / (factor * factor)) as u8;
            }
        }
    }
    out
}

/// The sheet: a title over the rows, each with its label (at 2 pixels to a font pixel) in a column
/// of `label_width` pixels, and its image shrunk to fit `image_width`.
pub fn contact_sheet(
    title: &[String],
    rows: &[Row],
    label_width: usize,
    image_width: usize,
) -> Image {
    let scale = 2;
    let columns = (label_width - 2 * PAD) / (ADVANCE * scale);
    let width = label_width + image_width + PAD;
    let title: Vec<String> = title
        .iter()
        .flat_map(|line| wrap(line, (width - 2 * PAD) / (ADVANCE * scale)))
        .collect();
    let title_height = title.len() * LINE * scale + 2 * PAD;
    // Each image is shrunk by a whole factor, so that the mean is of whole pixels.
    let shrunk: Vec<Option<Image>> = rows
        .iter()
        .map(|row| {
            row.image
                .as_ref()
                .map(|image| shrink(image, (image.width as usize).div_ceil(image_width).max(1)))
        })
        .collect();
    let label_lines: Vec<Vec<(Tone, String)>> = rows
        .iter()
        .map(|row| {
            row.label
                .iter()
                .flat_map(|(tone, text)| wrap(text, columns).into_iter().map(|l| (*tone, l)))
                .collect()
        })
        .collect();
    let heights: Vec<usize> = shrunk
        .iter()
        .zip(&label_lines)
        .map(|(image, lines)| {
            let text = lines.len() * LINE * scale + 2 * PAD;
            text.max(image.as_ref().map_or(0, |i| i.height as usize + 2 * PAD))
        })
        .collect();
    let height = title_height + heights.iter().sum::<usize>();
    let mut sheet = Image {
        width: width as u32,
        height: height as u32,
        rgba: BACKGROUND.repeat(width * height),
    };
    for (n, line) in title.iter().enumerate() {
        let tone = if n == 0 { HEADING } else { TEXT };
        draw_text(&mut sheet, PAD, PAD + n * LINE * scale, scale, line, tone);
    }
    let mut top = title_height;
    for ((lines, image), height) in label_lines.iter().zip(&shrunk).zip(&heights) {
        fill(&mut sheet, 0, top, width, 1, RULE);
        for (n, (tone, text)) in lines.iter().enumerate() {
            draw_text(
                &mut sheet,
                PAD,
                top + PAD + n * LINE * scale,
                scale,
                text,
                tone.colour(),
            );
        }
        if let Some(image) = image {
            let stride = image.width as usize * 4;
            for y in 0..image.height as usize {
                let to = ((top + PAD + y) * width + label_width) * 4;
                sheet.rgba[to..to + stride].copy_from_slice(&image.rgba[y * stride..][..stride]);
            }
        }
        top += height;
    }
    sheet
}

/// Pixels of margin round a label and an image.
const PAD: usize = 8;

#[cfg(test)]
mod tests {
    use super::*;

    fn blank(w: u32, h: u32) -> Image {
        Image {
            width: w,
            height: h,
            rgba: vec![0; (w * h * 4) as usize],
        }
    }

    fn lit(image: &Image) -> usize {
        image.rgba.chunks(4).filter(|p| p[3] != 0).count()
    }

    #[test]
    fn a_glyph_sets_pixels_and_a_space_sets_none() {
        let mut image = blank(40, 20);
        let w = draw_text(&mut image, 2, 2, 1, "A", TEXT);
        assert_eq!(w, ADVANCE);
        assert!(lit(&image) > 10);
        let mut image = blank(40, 20);
        draw_text(&mut image, 2, 2, 1, "   ", TEXT);
        assert_eq!(lit(&image), 0);
    }

    #[test]
    fn a_letter_is_the_rows_that_the_font_has_for_it() {
        // `I` is a vertical bar with a foot and a cap: seven rows, the middle column all lit.
        let mut image = blank(8, 8);
        draw_text(&mut image, 0, 0, 1, "I", TEXT);
        let at = |x: usize, y: usize| image.rgba[(y * 8 + x) * 4 + 3] != 0;
        assert!((0..7).all(|y| at(2, y)));
        assert!(at(1, 0) && at(3, 0) && at(1, 6) && at(3, 6));
        assert!(!at(0, 3) && !at(4, 3) && !(0..8).any(|x| at(x, 7)));
    }

    #[test]
    fn text_that_is_not_ascii_is_drawn_as_a_question_mark_and_nothing_panics() {
        let (mut a, mut b) = (blank(40, 20), blank(40, 20));
        draw_text(&mut a, 0, 0, 1, "\u{00b0}", TEXT);
        draw_text(&mut b, 0, 0, 1, "?", TEXT);
        assert_eq!(a, b);
        // Off the image's edge is clipped.
        draw_text(&mut a, 35, 15, 3, "WWW", TEXT);
    }

    #[test]
    fn every_printable_character_has_its_own_glyph() {
        for (a, glyph) in FONT.iter().enumerate() {
            for (b, other) in FONT.iter().enumerate().skip(a + 1) {
                assert_ne!(glyph, other, "{:?} and {:?}", a + 32, b + 32);
            }
        }
    }

    #[test]
    fn text_wraps_at_the_spaces_and_cuts_a_word_that_is_too_long() {
        assert_eq!(wrap("one two three four", 9), ["one two", "three", "four"]);
        assert_eq!(wrap("abcdefghij kl", 4), ["abcd", "efgh", "ij", "kl"]);
        assert!(wrap("", 10).is_empty());
        assert_eq!(wrap("short", 40), ["short"]);
    }

    #[test]
    fn shrinking_takes_the_mean_of_each_square() {
        let mut image = blank(4, 2);
        image.rgba[..8].copy_from_slice(&[0, 0, 0, 255, 100, 100, 100, 255]);
        image.rgba[16..24].copy_from_slice(&[200, 200, 200, 255, 100, 100, 100, 255]);
        let small = shrink(&image, 2);
        assert_eq!((small.width, small.height), (2, 1));
        assert_eq!(small.rgba[..4], [100, 100, 100, 255]);
    }

    #[test]
    fn the_sheet_has_a_row_for_each_shot_with_its_image_beside_its_label() {
        let image = Image {
            width: 64,
            height: 36,
            rgba: [10, 200, 30, 255].repeat(64 * 36),
        };
        let rows = vec![
            Row {
                label: vec![
                    (Tone::Heading, "orbit".into()),
                    (Tone::Text, "found at lat 3, lon 4".into()),
                ],
                image: Some(image),
            },
            Row {
                label: vec![
                    (Tone::Heading, "volcano".into()),
                    (Tone::Missing, "MISSING: no volcano yet".into()),
                ],
                image: None,
            },
        ];
        let sheet = contact_sheet(&["tour".into()], &rows, 200, 64);
        assert_eq!(sheet.width as usize, 200 + 64 + PAD);
        // The image is there, in its column, and the label's text is in its own.
        let at = |x: usize, y: usize| {
            let i = (y * sheet.width as usize + x) * 4;
            [sheet.rgba[i], sheet.rgba[i + 1], sheet.rgba[i + 2]]
        };
        let found = (0..sheet.height as usize)
            .filter(|&y| at(200 + 10, y) == [10, 200, 30])
            .count();
        assert_eq!(found, 36);
        let text = (0..sheet.height as usize)
            .flat_map(|y| (0..200).map(move |x| (x, y)))
            .filter(|&(x, y)| at(x, y) == [221, 221, 221])
            .count();
        assert!(text > 50, "{text}");
        // The missing shot's line is in its own colour, and it takes a row of its own.
        let missing = (0..sheet.height as usize)
            .flat_map(|y| (0..200).map(move |x| (x, y)))
            .any(|(x, y)| at(x, y) == [255, 110, 90]);
        assert!(missing);
    }
}
