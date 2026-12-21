//! The desktop's accent colour, from XSETTINGS (freedesktop.org), which
//! tells X clients the look of the desktop. There is no standard key for
//! the accent: PawShell publishes `Paw/AccentColor`, by its own X server and
//! in its session on Unix alike.

const KEY: &[u8] = b"Paw/AccentColor";
/// Where nobody tells an accent.
pub const DEFAULT: u32 = 0x90e7ff;

/// The accent in a value of `_XSETTINGS_SETTINGS`, 0xRRGGBB.
pub fn find(data: &[u8]) -> Option<u32> {
    let big = *data.first()? != 0;
    let u16_at = |at: usize| -> Option<u16> {
        let b = data.get(at..at + 2)?.try_into().ok()?;
        Some(if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    };
    let u32_at = |at: usize| -> Option<usize> {
        let b = data.get(at..at + 4)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        } as usize)
    };
    // Byte order, serial and the number of settings; each is a type, the
    // length of its name, the name, a serial and the value.
    let mut at = 12;
    for _ in 0..u32_at(8)? {
        let kind = *data.get(at)?;
        let length = usize::from(u16_at(at + 2)?);
        let name = data.get(at + 4..at + 4 + length)?;
        let value = at + 4 + length.next_multiple_of(4) + 4;
        at = match kind {
            0 => value + 4,
            1 => value + 4 + u32_at(value)?.checked_next_multiple_of(4)?,
            2 => value + 8,
            _ => return None,
        };
        if kind == 2 && name == KEY {
            // Red, green, blue, 16 bits each.
            let part = |i: usize| Some(u32::from(u16_at(value + 2 * i)? >> 8));
            return Some(part(0)? << 16 | part(1)? << 8 | part(2)?);
        }
    }
    None
}

#[test]
fn finds_the_accent_among_settings() {
    for big in [false, true] {
        let two = |v: u16| {
            if big {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let four = |v: u32| {
            if big {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let head = |kind: u8, name: &str| {
            let mut out = vec![kind, 0];
            out.extend(two(name.len() as u16));
            out.extend(name.bytes());
            out.resize(out.len().next_multiple_of(4), 0);
            out.extend(four(7));
            out
        };
        let mut data = vec![u8::from(big), 0, 0, 0];
        data.extend(four(7));
        data.extend(four(3));
        data.extend(head(1, "Gtk/FontName"));
        data.extend(four(7));
        data.extend(b"Sans 10\0");
        data.extend(head(0, "Paw/Contrast"));
        data.extend(four(0));
        assert_eq!(find(&data), None);
        data.extend(head(2, "Paw/AccentColor"));
        for part in [0x2f2f, 0x7b7b, 0xf5f5, 0xffff] {
            data.extend(two(part));
        }
        assert_eq!(find(&data), Some(0x2f7bf5));
        assert_eq!(find(&data[..data.len() - 6]), None);
    }
    assert_eq!(find(&[]), None);
}
