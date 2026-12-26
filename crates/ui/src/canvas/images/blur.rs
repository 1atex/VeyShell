use super::D2D_SIZE_U;

// Downsample before filtering. Keep BGRA premultiplied through both steps.
pub(super) fn preview(size: D2D_SIZE_U, pixels: &[u8], edge: usize) -> (D2D_SIZE_U, Vec<u8>) {
    let (w, h) = (size.width as usize, size.height as usize);
    let longest = w.max(h);
    let scale = |n: usize| (n * edge.min(longest) / longest).max(1);
    let (width, height) = (scale(w), scale(h));
    let mut image = vec![0; width * height * 4];
    for y in 0..height {
        let rows = y * h / height..(y + 1) * h / height;
        for x in 0..width {
            let cols = x * w / width..(x + 1) * w / width;
            let count = (rows.len() * cols.len()) as u32;
            let mut sum = [0u32; 4];
            for row in rows.clone() {
                let offset = row * w;
                let span = &pixels[(offset + cols.start) * 4..(offset + cols.end) * 4];
                for px in span.chunks_exact(4) {
                    for i in 0..4 {
                        sum[i] += u32::from(px[i]);
                    }
                }
            }
            let offset = (y * width + x) * 4;
            image[offset..offset + 4]
                .copy_from_slice(&sum.map(|v| ((v + count / 2) / count) as u8));
        }
    }
    let mut temp = vec![0; image.len()];
    for _ in 0..2 {
        filter_transposed(&image, &mut temp, width, height);
        filter_transposed(&temp, &mut image, height, width);
    }
    (
        D2D_SIZE_U {
            width: width as u32,
            height: height as u32,
        },
        image,
    )
}

fn filter_transposed(source: &[u8], target: &mut [u8], width: usize, height: usize) {
    for (y, row) in source.chunks_exact(width * 4).enumerate() {
        for x in 0..width {
            let mut sum = [0u16; 4];
            for step in -2..=2 {
                let offset = x.saturating_add_signed(step).min(width - 1) * 4;
                for i in 0..4 {
                    sum[i] += u16::from(row[offset + i]);
                }
            }
            let offset = (x * height + y) * 4;
            target[offset..offset + 4].copy_from_slice(&sum.map(|v| ((v + 2) / 5) as u8));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_and_uniform_including_narrow_inputs() {
        for (width, height) in [(1, 1), (1, 1280), (641, 1), (1001, 997)] {
            let pixels = [12, 45, 28, 62].repeat((width * height) as usize);
            for limit in [192, 80] {
                let (size, data) = preview(D2D_SIZE_U { width, height }, &pixels, limit);
                assert!(size.width.min(size.height) >= 1);
                assert!(size.width.max(size.height) as usize <= limit);
                assert_eq!(data.len(), (size.width * size.height * 4) as usize);
                assert_eq!(&data, &pixels[..data.len()]);
            }
        }
    }

    #[test]
    fn stronger_blur_spreads_a_hard_edge_further() {
        let size = D2D_SIZE_U {
            width: 640,
            height: 1,
        };
        let mut pixels = vec![0; 640 * 4];
        pixels[320 * 4..].fill(255);
        let sample = |edge| {
            let (_, data) = preview(size, &pixels, edge);
            assert!(data.chunks_exact(4).all(|p| p[0] == p[3]));
            assert_eq!(data[0], 0);
            assert_eq!(data[data.len() - 1], 255);
            data[(edge / 2 - edge / 80) * 4]
        };
        assert!(sample(80) > sample(192));
        assert!(sample(192) > 0);
    }
}
