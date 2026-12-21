use crate::picture::Picture;

/// As large as the original shows them.
pub const SIZE: usize = 30;

// _NET_WM_ICON is a sequence of width, height, then straight ARGB pixels.
pub fn small(mut words: &[u32]) -> Option<Picture> {
    let mut best = None;
    let mut distance = u32::MAX;
    while let [w, h, tail @ ..] = words {
        if *w == 0 || *h == 0 || *w > 4096 || *h > 4096 {
            break;
        }
        let Some((image, rest)) = tail.split_at_checked((*w * *h) as usize) else {
            break;
        };
        // Shrinking keeps an icon sharp, enlarging does not.
        let short = (SIZE as u32).saturating_sub(*w.min(h));
        let score = w.max(h).abs_diff(SIZE as u32) + short * 100;
        if score < distance {
            distance = score;
            best = Some((*w as usize, *h as usize, image));
        }
        words = rest;
    }
    let (width, height, image) = best?;
    let icon = Picture {
        width,
        height,
        pixels: image.iter().map(|p| premultiplied(*p)).collect(),
    };
    Some(icon.scaled(SIZE, SIZE))
}
fn premultiplied(p: u32) -> u32 {
    let a = p >> 24;
    let part = |shift: u32| ((((p >> shift) & 255) * a + 127) / 255) << shift;
    a << 24 | part(16) | part(8) | part(0)
}
#[test]
fn icon_data() {
    assert!(small(&[u32::MAX, 23]).is_none());
    assert!(small(&[32, 32, 1]).is_none());
    let icon = small(&[1, 1, 0, 2, 1, 0xff123456, 0]).unwrap();
    assert_eq!(icon.pixels[0], 0xff123456);
    assert_eq!(icon.pixels[SIZE - 1], 0);
    assert_eq!(premultiplied(0x80ff_0000), 0x8080_0000);
}

// Some clients expose only the ICCCM icon pixmap. Read the common
// TrueColor format and respect its optional one-bit transparency mask.
fn legacy(x: &crate::x::X, id: u32) -> Option<Picture> {
    use x11rb::{connection::Connection, protocol::xproto::*};
    let hints = x.values(id, AtomEnum::WM_HINTS.into()).ok()?;
    let flags = *hints.first()?;
    let pix = *hints.get(3)?;
    if flags & 4 == 0 || pix == 0 {
        return None;
    }
    let g = x.c.get_geometry(pix).ok()?.reply().ok()?;
    if !matches!(g.depth, 24 | 32)
        || g.width > 512
        || g.height > 512
        || g.width == 0
        || g.height == 0
    {
        return None;
    }
    let read = |w| {
        x.c.get_image(ImageFormat::Z_PIXMAP, w, 0, 0, g.width, g.height, u32::MAX)
            .ok()?
            .reply()
            .ok()
    };
    let data = read(pix)?;
    let mask = if flags & 32 != 0 {
        read(*hints.get(7)?)
    } else {
        None
    };
    let w = usize::from(g.width);
    let stride = w.div_ceil(usize::from(x.c.setup().bitmap_format_scanline_pad))
        * usize::from(x.c.setup().bitmap_format_scanline_pad)
        / 8;
    let mut words = vec![u32::from(g.width), u32::from(g.height)];
    for (i, p) in data.data.as_chunks::<4>().0.iter().enumerate() {
        let col = i % w;
        let opaque = mask.as_ref().is_none_or(|m| {
            m.data
                .get(i / w * stride + col / 8)
                .is_some_and(|byte| byte & (1 << (col % 8)) != 0)
        });
        words.push(u32::from_le_bytes([
            p[0],
            p[1],
            p[2],
            if opaque { 255 } else { 0 },
        ]));
    }
    small(&words)
}

pub fn load(x: &crate::x::X, id: u32) -> Option<Picture> {
    use x11rb::protocol::xproto::*;
    // A single 256px icon already exceeds the generic property reader.
    let icon =
        x.c.get_property(
            false,
            id,
            x.a._NET_WM_ICON,
            AtomEnum::CARDINAL,
            0,
            1_048_576,
        )
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| small(&r.value32()?.collect::<Vec<_>>()));
    if icon.is_some() {
        return icon;
    }
    #[cfg(windows)]
    if x.paw {
        return crate::native::icon(x, id);
    }
    legacy(x, id)
}
