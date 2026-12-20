// _NET_WM_ICON is a sequence of width, height, then straight ARGB pixels.
pub fn small(mut words: &[u32]) -> Option<Vec<u8>> {
    let mut best = None;
    let mut distance = u32::MAX;
    while let [w, h, tail @ ..] = words {
        if *w == 0 || *h == 0 || *w > 4096 || *h > 4096 {
            break;
        }
        let Some((image, rest)) = tail.split_at_checked((*w * *h) as usize) else {
            break;
        };
        let score = w.abs_diff(32) + h.abs_diff(32);
        if score < distance {
            distance = score;
            best = Some((*w as usize, *h as usize, image));
        }
        words = rest;
    }
    let (w, h, image) = best?;
    let mut pixels = Vec::with_capacity(24 * 24 * 4);
    for y in 0..24 {
        for x in 0..24 {
            let color = image[(y * h / 24) * w + x * w / 24];
            let a = color >> 24;
            for (shift, bg) in [(0, 0x26), (8, 0x1b), (16, 0x17)] {
                pixels.push(((((color >> shift) & 255) * a + bg * (255 - a) + 127) / 255) as u8);
            }
            pixels.push(255);
        }
    }
    Some(pixels)
}
#[test]
fn icon_data() {
    assert!(small(&[u32::MAX, 23]).is_none());
    assert!(small(&[32, 32, 1]).is_none());
    let icon = small(&[1, 1, 0, 2, 1, 0xff123456, 0]).unwrap();
    assert_eq!(&icon[..4], &[0x56, 0x34, 0x12, 255]);
    assert_eq!(&icon[92..96], &[0x26, 0x1b, 0x17, 255]);
}
