const TOP_RGB: [f32; 3] = [251.0, 191.0, 36.0];
const LEFT_RGB: [f32; 3] = [245.0, 158.0, 11.0];
const RIGHT_RGB: [f32; 3] = [217.0, 119.0, 6.0];
const RIM_RGB: [f32; 3] = [252.0, 211.0, 77.0];
const RIM_ALPHA: f32 = 0.55;
const RIM_HALF_WIDTH_SQ: f32 = 0.16;

const HEX_VERTICES: [(f32, f32); 6] = [
    (12.0, 1.6),
    (21.0, 6.8),
    (21.0, 17.2),
    (12.0, 22.4),
    (3.0, 17.2),
    (3.0, 6.8),
];

pub fn rasterize_rgba(size: u32) -> Vec<u8> {
    if size == 0 {
        return Vec::new();
    }
    const GRID: u32 = 8;
    let inv_size = 24.0 / (size as f32);
    let inv_samples = 1.0 / ((GRID * GRID) as f32);
    let mut out = vec![0_u8; (size as usize) * (size as usize) * 4];

    for py in 0..size {
        let uy0 = (py as f32) * inv_size;
        let uy1 = ((py + 1) as f32) * inv_size;
        if uy1 < 1.2 || uy0 > 22.8 {
            continue;
        }
        for px in 0..size {
            let ux0 = (px as f32) * inv_size;
            let ux1 = ((px + 1) as f32) * inv_size;
            if ux1 < 2.6 || ux0 > 21.4 {
                continue;
            }
            let mut sum = [0.0_f32; 4];
            for sy in 0..GRID {
                let uy = ((py as f32) + ((sy as f32) + 0.5) / (GRID as f32)) * inv_size;
                for sx in 0..GRID {
                    let ux = ((px as f32) + ((sx as f32) + 0.5) / (GRID as f32)) * inv_size;
                    let sample = sample_subpixel(ux, uy);
                    sum[0] += sample[0];
                    sum[1] += sample[1];
                    sum[2] += sample[2];
                    sum[3] += sample[3];
                }
            }
            let alpha = sum[3] * inv_samples;
            if alpha > 0.0 {
                let idx = ((py * size + px) as usize) * 4;
                if let Some(pixel) = out.get_mut(idx..idx + 4) {
                    pixel[0] = ((sum[0] * inv_samples) / alpha).clamp(0.0, 255.0).round() as u8;
                    pixel[1] = ((sum[1] * inv_samples) / alpha).clamp(0.0, 255.0).round() as u8;
                    pixel[2] = ((sum[2] * inv_samples) / alpha).clamp(0.0, 255.0).round() as u8;
                    pixel[3] = (alpha * 255.0).clamp(0.0, 255.0).round() as u8;
                }
            }
        }
    }
    out
}

fn sample_subpixel(ux: f32, uy: f32) -> [f32; 4] {
    let dx = ux - 12.0;
    let dy = uy - 12.0;
    let inside = dx.abs() <= 9.0 && (5.2 * dx.abs() + 9.0 * dy.abs()) <= 93.6;

    let mut min_dist_sq = f32::MAX;
    for (idx, &a) in HEX_VERTICES.iter().enumerate() {
        let b = HEX_VERTICES[(idx + 1) % HEX_VERTICES.len()];
        let vx = b.0 - a.0;
        let vy = b.1 - a.1;
        let wx = ux - a.0;
        let wy = uy - a.1;
        let t = ((wx * vx + wy * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
        let rx = ux - (a.0 + t * vx);
        let ry = uy - (a.1 + t * vy);
        let dist_sq = rx * rx + ry * ry;
        if dist_sq < min_dist_sq {
            min_dist_sq = dist_sq;
        }
    }
    let on_rim = min_dist_sq <= RIM_HALF_WIDTH_SQ;

    if !inside {
        if on_rim {
            return [
                RIM_RGB[0] * RIM_ALPHA,
                RIM_RGB[1] * RIM_ALPHA,
                RIM_RGB[2] * RIM_ALPHA,
                RIM_ALPHA,
            ];
        }
        return [0.0, 0.0, 0.0, 0.0];
    }

    let facet = if 9.0 * dy + 5.2 * dx.abs() <= 0.0 {
        TOP_RGB
    } else if dx < 0.0 {
        LEFT_RGB
    } else {
        RIGHT_RGB
    };

    if on_rim {
        let keep = 1.0 - RIM_ALPHA;
        [
            RIM_RGB[0] * RIM_ALPHA + facet[0] * keep,
            RIM_RGB[1] * RIM_ALPHA + facet[1] * keep,
            RIM_RGB[2] * RIM_ALPHA + facet[2] * keep,
            1.0,
        ]
    } else {
        [facet[0], facet[1], facet[2], 1.0]
    }
}

pub fn encode_png(size: u32) -> Vec<u8> {
    let rgba = rasterize_rgba(size);
    encode_png_rgba(size, &rgba)
}

pub fn encode_ico(sizes: &[u32]) -> Vec<u8> {
    let frames: Vec<(u32, Vec<u8>)> = sizes
        .iter()
        .copied()
        .filter(|&size| size > 0)
        .map(|size| (size, encode_png(size)))
        .collect();

    let mut ico = Vec::new();
    ico.extend_from_slice(&0_u16.to_le_bytes());
    ico.extend_from_slice(&1_u16.to_le_bytes());
    ico.extend_from_slice(&(frames.len() as u16).to_le_bytes());

    let mut offset = 6_u32 + (frames.len() as u32) * 16;
    for (size, png) in &frames {
        let dim = if *size >= 256 { 0_u8 } else { *size as u8 };
        let len = png.len() as u32;
        ico.extend_from_slice(&[dim, dim, 0, 0]);
        ico.extend_from_slice(&1_u16.to_le_bytes());
        ico.extend_from_slice(&32_u16.to_le_bytes());
        ico.extend_from_slice(&len.to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset = offset.saturating_add(len);
    }
    for (_, png) in &frames {
        ico.extend_from_slice(png);
    }
    ico
}

fn encode_png_rgba(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mut png = Vec::from(&b"\x89PNG\r\n\x1a\n"[..]);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&size.to_be_bytes());
    ihdr.extend_from_slice(&size.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    append_png_chunk(&mut png, *b"IHDR", &ihdr);

    let row_bytes = (size as usize) * 4;
    let mut raw = Vec::with_capacity((row_bytes + 1) * (size as usize));
    if row_bytes > 0 {
        for row in rgba.chunks_exact(row_bytes) {
            raw.push(0);
            raw.extend_from_slice(row);
        }
    }

    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let total_blocks = raw.len().div_ceil(65_535).max(1);
    if raw.is_empty() {
        zlib.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    } else {
        for (idx, block) in raw.chunks(65_535).enumerate() {
            let len = block.len() as u16;
            zlib.push(u8::from(idx + 1 == total_blocks));
            zlib.extend_from_slice(&len.to_le_bytes());
            zlib.extend_from_slice(&(!len).to_le_bytes());
            zlib.extend_from_slice(block);
        }
    }

    let mut s1 = 1_u32;
    let mut s2 = 0_u32;
    for &byte in &raw {
        s1 = (s1 + u32::from(byte)) % 65_521;
        s2 = (s2 + s1) % 65_521;
    }
    zlib.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
    append_png_chunk(&mut png, *b"IDAT", &zlib);
    append_png_chunk(&mut png, *b"IEND", &[]);
    png
}

fn append_png_chunk(out: &mut Vec<u8>, kind: [u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(payload);

    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in kind.iter().chain(payload.iter()) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}
