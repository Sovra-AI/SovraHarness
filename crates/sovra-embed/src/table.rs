//! The int8 embedding table produced by `cargo xtask fetch-embedder`.
//!
//! Layout (little-endian): `b"SVE1"`, `rows: u32`, `dim: u32`, `rows × f32` per-row
//! scales, then `rows × dim` signed bytes. Row `r` decodes as `scale[r] * byte`.

const MAGIC: &[u8; 4] = b"SVE1";
const HEADER: usize = 12;

#[derive(Debug)]
pub(crate) struct Table {
    rows: usize,
    dim: usize,
    scales: Vec<f32>,
    values: &'static [u8],
}

impl Table {
    pub(crate) fn parse(bytes: &'static [u8]) -> Option<Self> {
        let header = bytes.get(..HEADER)?;
        if &header[..4] != MAGIC {
            return None;
        }
        let rows = usize::try_from(read_u32(&header[4..8])).ok()?;
        let dim = usize::try_from(read_u32(&header[8..12])).ok()?;
        let scales_end = HEADER.checked_add(rows.checked_mul(4)?)?;
        let values_end = scales_end.checked_add(rows.checked_mul(dim)?)?;
        if bytes.len() != values_end || dim == 0 {
            return None;
        }
        let scales = bytes[HEADER..scales_end]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect();
        Some(Self {
            rows,
            dim,
            scales,
            values: &bytes[scales_end..],
        })
    }

    pub(crate) fn dim(&self) -> usize {
        self.dim
    }

    #[cfg(test)]
    pub(crate) fn rows(&self) -> usize {
        self.rows
    }

    /// Mean of the token rows, L2-normalised; a zero vector when no token is known.
    #[cfg(test)]
    pub(crate) fn pool(&self, ids: &[u32]) -> Vec<f32> {
        let mut sum = Vec::with_capacity(self.dim);
        self.pool_into(ids, &mut sum);
        sum
    }

    /// Mean of the token rows, L2-normalised, written into `sum`; a zero vector when
    /// no token is known.
    pub(crate) fn pool_into(&self, ids: &[u32], sum: &mut Vec<f32>) {
        sum.clear();
        sum.resize(self.dim, 0.0_f32);
        let mut count = 0_usize;
        for &id in ids {
            let Ok(row) = usize::try_from(id) else {
                continue;
            };
            if row >= self.rows {
                continue;
            }
            let scale = self.scales[row];
            let start = row * self.dim;
            let row_bytes = &self.values[start..start + self.dim];
            let (sum_chunks, sum_rem) = sum.as_chunks_mut::<8>();
            let (byte_chunks, byte_rem) = row_bytes.as_chunks::<8>();
            for (acc, bytes) in sum_chunks.iter_mut().zip(byte_chunks) {
                for i in 0..8 {
                    acc[i] += scale * f32::from(bytes[i].cast_signed());
                }
            }
            for (acc, &byte) in sum_rem.iter_mut().zip(byte_rem) {
                *acc += scale * f32::from(byte.cast_signed());
            }
            count = count.saturating_add(1);
        }
        if count == 0 {
            return;
        }
        let inv_norm = 1.0_f32 / l2_norm_sq(sum).sqrt().max(1e-12);
        // Mean then normalise equals normalising the sum directly.
        let (sum_chunks, sum_rem) = sum.as_chunks_mut::<8>();
        for acc in sum_chunks {
            for v in acc {
                *v *= inv_norm;
            }
        }
        for v in sum_rem {
            *v *= inv_norm;
        }
    }
}

fn l2_norm_sq(values: &[f32]) -> f32 {
    let mut s0 = 0.0_f32;
    let mut s1 = 0.0_f32;
    let mut s2 = 0.0_f32;
    let mut s3 = 0.0_f32;
    let (chunks, rem) = values.as_chunks::<4>();
    for c in chunks {
        s0 += c[0] * c[0];
        s1 += c[1] * c[1];
        s2 += c[2] * c[2];
        s3 += c[3] * c[3];
    }
    let mut total = (s0 + s1) + (s2 + s3);
    for &v in rem {
        total += v * v;
    }
    total
}

fn read_u32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table_bytes() -> &'static [u8] {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend(0.5_f32.to_le_bytes());
        bytes.extend(1.0_f32.to_le_bytes());
        bytes.extend([2_i8, 0].map(i8::cast_unsigned));
        bytes.extend([0_i8, -4].map(i8::cast_unsigned));
        Vec::leak(bytes)
    }

    #[test]
    fn parses_and_pools_scaled_rows() {
        let table = Table::parse(table_bytes()).expect("valid table");
        assert_eq!((table.rows(), table.dim()), (2, 2));
        assert_eq!(table.pool(&[0]), vec![1.0, 0.0]);
        let both = table.pool(&[0, 1, 99]);
        let expected = 1.0 / 17_f32.sqrt();
        assert!((both[0] - expected).abs() < 1e-6 && (both[1] + 4.0 * expected).abs() < 1e-6);
        assert_eq!(table.pool(&[]), vec![0.0, 0.0]);
    }

    #[test]
    fn rejects_truncated_or_foreign_bytes() {
        let bytes = table_bytes();
        assert!(Table::parse(&bytes[..bytes.len() - 1]).is_none());
        assert!(Table::parse(b"NOPE\0\0\0\0\0\0\0\0").is_none());
        assert!(Table::parse(b"SV").is_none());
    }
}
