use ab_glyph::{point, Font, FontRef, ScaleFont};
use std::sync::OnceLock;
use tiny_skia::{Color, Mask, Paint, Pixmap, Rect, Transform};

fn font(bold: bool) -> &'static FontRef<'static> {
    static FONTS: OnceLock<[FontRef<'static>; 2]> = OnceLock::new();
    &FONTS.get_or_init(|| {
        [
            FontRef::try_from_slice(dejavu::sans::regular()).expect("bundled DejaVu Sans"),
            FontRef::try_from_slice(dejavu::sans::bold()).expect("bundled DejaVu Sans Bold"),
        ]
    })[bold as usize]
}

pub(super) fn width(text: &str, size: f32, bold: bool) -> f32 {
    let font = font(bold).as_scaled(size);
    text.chars().map(|c| font.h_advance(font.glyph_id(c))).sum()
}

pub(super) fn draw(
    image: &mut Pixmap,
    text: &str,
    x: f32,
    y: f32,
    size: f32,
    bold: bool,
    color: Color,
) {
    let font = font(bold).as_scaled(size);
    let mut x = x;
    let w = image.width();
    let h = image.height();
    let source = color.to_color_u8();
    for c in text.chars() {
        let id = font.glyph_id(c);
        let glyph = id.with_scale_and_position(size, point(x, y + font.ascent()));
        x += font.h_advance(id);
        let Some(outline) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outline.px_bounds();
        outline.draw(|dx, dy, coverage| {
            let px = bounds.min.x as i32 + dx as i32;
            let py = bounds.min.y as i32 + dy as i32;
            if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
                return;
            }
            let index = ((py as usize * w as usize) + px as usize) * 4;
            let dest = &mut image.data_mut()[index..index + 4];
            let alpha = (coverage * (source.alpha() as f32)).round() as u16;
            blend(dest, [source.red(), source.green(), source.blue()], alpha);
        });
    }
}

fn blend(dest: &mut [u8], [r, g, b]: [u8; 3], alpha: u16) {
    for (out, src) in dest.iter_mut().zip([r, g, b, 255]) {
        *out = ((src as u16 * alpha + (*out as u16) * (255 - alpha) + 127) / 255) as u8;
    }
}

pub(super) fn stamp(image: &mut Pixmap, mask: &Mask, x: i32, y: i32, ink: [u8; 3]) {
    let width = image.width() as i32;
    let height = image.height() as i32;
    let start = (-x).max(0);
    let end = (width - x).min(mask.width() as i32);
    if start >= end {
        return;
    }
    for dy in (-y).max(0)..(height - y).min(mask.height() as i32) {
        let row = &mask.data()[dy as usize * mask.width() as usize..];
        let offset = (((y + dy) * width + x + start) * 4) as usize;
        let pixels = image.data_mut()[offset..].as_chunks_mut::<4>().0;
        for (&coverage, pixel) in row[start as usize..end as usize].iter().zip(pixels) {
            if coverage != 0 {
                blend(pixel, ink, u16::from(coverage));
            }
        }
    }
}

pub struct Label {
    pub text: String,
    /// Top/left of the text before justification.
    pub position: [f32; 2],
    pub align: [f32; 2],
    pub size: f32,
    pub color: Color,
    pub bold: bool,
}

pub fn place_labels(image: &mut Pixmap, labels: Vec<Label>) {
    let columns = image.width().div_ceil(4) as usize;
    let rows = image.height().div_ceil(4) as usize;
    let mut used = vec![false; columns * rows];
    // The higher-priority chart objects get first choice of label space.
    for label in labels.into_iter().rev() {
        let len = width(&label.text, label.size, label.bold);
        let x = label.position[0] - label.align[0] * len;
        let y = label.position[1] - label.align[1] * label.size;
        let x0 = (x - 2.).max(0.) as usize / 4;
        let y0 = (y - 2.).max(0.) as usize / 4;
        let x1 = (((x + len + 2.) / 4.).ceil() as usize).min(columns);
        let y1 = (((y + label.size + 2.) / 4.).ceil() as usize).min(rows);
        if x0 >= x1
            || y0 >= y1
            || (y0..y1).any(|row| used[row * columns + x0..row * columns + x1].contains(&true))
        {
            continue;
        }
        for row in y0..y1 {
            used[row * columns + x0..row * columns + x1].fill(true);
        }
        draw(
            image,
            &label.text,
            x,
            y,
            label.size,
            label.bold,
            label.color,
        );
    }
}

pub fn warnings(image: &mut Pixmap, warnings: &[String]) -> Result<(), String> {
    if warnings.is_empty() {
        return Ok(());
    }
    let available = image.width() as f32 - 8.;
    let mut lines = Vec::new();
    const SIZE: f32 = 15.;
    const HEIGHT: f32 = 17.;
    for warning in warnings {
        let mut line = String::new();
        let mut used = 0.;
        for word in warning.split_whitespace() {
            let len = width(word, SIZE, true);
            if len > available {
                return Err("Map is too small for the required chart warning".into());
            }
            if !line.is_empty() && used + width(" ", SIZE, true) + len > available {
                lines.push(std::mem::take(&mut line));
                used = 0.;
            }
            if !line.is_empty() {
                line.push(' ');
                used += width(" ", SIZE, true);
            }
            line.push_str(word);
            used += len;
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    let height = lines.len() as f32 * HEIGHT + 6.;
    if height > image.height() as f32 {
        return Err("Map is too small for the required chart warnings".into());
    }
    let y = image.height() as f32 - height;
    let rect =
        Rect::from_xywh(0., y, image.width() as f32, height).ok_or("Invalid warning extent")?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 225, 100, 255);
    image.fill_rect(rect, &paint, Transform::identity(), None);
    for (i, line) in lines.iter().enumerate() {
        draw(
            image,
            line,
            4.,
            y + 3. + i as f32 * HEIGHT,
            SIZE,
            true,
            Color::BLACK,
        );
    }
    Ok(())
}

/// The numeric and string printf conversions used in the pinned TE lookup rules.
pub fn format_label(format: &str, value: &str) -> Option<String> {
    let start = format.find('%')?;
    let end = start + format[start..].find(['s', 'f', 'd'])?;
    let spec = &format[start + 1..end];
    let replacement = match format.as_bytes()[end] {
        b's' => value.to_owned(),
        b'f' | b'd' => {
            let number = value.parse::<f64>().ok()?;
            if !number.is_finite() {
                return None;
            }
            let spec = spec.trim_end_matches('l');
            let (pad, precision) = spec.split_once('.').unwrap_or((spec, "0"));
            let precision = precision.parse::<usize>().ok()?.min(6);
            let pad = pad.parse::<usize>().unwrap_or(0).min(12);
            if spec.starts_with('0') {
                format!("{number:0pad$.precision$}")
            } else {
                format!("{number:pad$.precision$}")
            }
        }
        _ => return None,
    };
    Some(
        format!("{}{}{}", &format[..start], replacement, &format[end + 1..])
            .trim()
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalogue_bearings_and_vertical_clearances() {
        assert_eq!(format_label("%03.0lf deg", "5").as_deref(), Some("005 deg"));
        assert_eq!(
            format_label("clr %4.1lf", "20.1").as_deref(),
            Some("clr 20.1")
        );
    }
    #[test]
    fn warning_must_fit() {
        let mut image = Pixmap::new(20, 12).unwrap();
        assert!(warnings(&mut image, &["SSE 25 expired permit".into()]).is_err());
        let mut image = Pixmap::new(256, 256).unwrap();
        warnings(&mut image, &["SSE 25 expired permit".into()]).unwrap();
        assert!(image
            .pixels()
            .iter()
            .any(|p| p.alpha() == 255 && p.red() < 40));
    }
}
