//! Pictures sent to the server: icons, and windows' previews where it has
//! no RENDER to scale them with (the core protocol cannot).

/// Pixels as X has them in 32-bit images: premultiplied 0xAARRGGBB.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

/// Source pixels and weights for each target pixel along one axis. The
/// kernel is a triangle as wide as the reduction, so nothing is skipped
/// when shrinking, and enlarging is linear.
fn kernel(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let scale = from as f32 / to as f32;
    let radius = scale.max(1.);
    (0..to)
        .map(|i| {
            let center = (i as f32 + 0.5) * scale - 0.5;
            let first = (center - radius).ceil().max(0.) as usize;
            let last = ((center + radius).floor() as usize).min(from - 1);
            let mut weights: Vec<f32> = (first..=last)
                .map(|s| (1. - (s as f32 - center).abs() / radius).max(0.))
                .collect();
            let sum: f32 = weights.iter().sum();
            weights.iter_mut().for_each(|w| *w /= sum);
            (first, weights)
        })
        .collect()
}

impl Picture {
    pub fn scaled(&self, width: usize, height: usize) -> Self {
        if (width, height) == (self.width, self.height) {
            return self.clone();
        }
        let columns = kernel(self.width, width);
        let mut rows = Vec::with_capacity(width * self.height);
        for line in self.pixels.chunks_exact(self.width) {
            for (first, weights) in &columns {
                let mut sum = [0f32; 4];
                for (p, w) in line[*first..].iter().zip(weights) {
                    for (s, c) in sum.iter_mut().zip(p.to_le_bytes()) {
                        *s += f32::from(c) * w;
                    }
                }
                rows.push(sum);
            }
        }
        let mut pixels = Vec::with_capacity(width * height);
        let mut line = vec![[0f32; 4]; width];
        for (first, weights) in kernel(self.height, height) {
            line.fill([0.; 4]);
            for (row, w) in rows[first * width..].chunks_exact(width).zip(&weights) {
                for (sum, p) in line.iter_mut().zip(row) {
                    for (s, c) in sum.iter_mut().zip(p) {
                        *s += c * w;
                    }
                }
            }
            pixels.extend(
                line.iter()
                    .map(|p| u32::from_le_bytes(p.map(|c| (c + 0.5) as u8))),
            );
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.pixels.iter().flat_map(|p| p.to_le_bytes()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scaling_averages_instead_of_skipping() {
        // One-pixel stripes: skipping pixels would give black or white.
        let stripes = Picture {
            width: 8,
            height: 8,
            pixels: [0xff00_0000, 0xffff_ffff].repeat(32),
        };
        for p in stripes.scaled(2, 2).pixels {
            assert!((0x68..0x98).contains(&(p & 255)), "{p:x}");
            assert_eq!(p >> 24, 255);
        }
        let dot = Picture {
            width: 1,
            height: 1,
            pixels: vec![0xff12_3456],
        };
        assert_eq!(dot.scaled(3, 5).pixels, [0xff12_3456; 15]);
    }
}
