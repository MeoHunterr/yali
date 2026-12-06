pub(crate) fn describe_file_type(file_type: u32) -> (String, u32) {
    let (label, bpw_x100) = match file_type {
        0 => ("F32", 3200),
        1 => ("F16", 1600),
        2 => ("Q4_0", 450),
        3 => ("Q4_1", 500),
        4 => ("Q4_1_SOME_F16", 550),
        7 => ("Q8_0", 850),
        8 => ("Q5_0", 550),
        9 => ("Q5_1", 600),
        10 => ("Q2_K", 263),
        11 => ("Q3_K_S", 344),
        12 => ("Q3_K_M", 390),
        13 => ("Q3_K_L", 427),
        14 => ("Q4_K_S", 458),
        15 => ("Q4_K_M", 485),
        16 => ("Q5_K_S", 554),
        17 => ("Q5_K_M", 569),
        18 => ("Q6_K", 656),
        19 => ("IQ2_XXS", 206),
        20 => ("IQ2_XS", 231),
        21 => ("Q2_K_S", 250),
        22 => ("IQ3_XS", 330),
        23 => ("IQ3_XXS", 306),
        24 => ("IQ1_S", 156),
        25 => ("IQ4_NL", 450),
        26 => ("IQ3_S", 344),
        27 => ("IQ3_M", 366),
        28 => ("IQ2_S", 250),
        29 => ("IQ2_M", 270),
        30 => ("IQ4_XS", 425),
        31 => ("IQ1_M", 175),
        32 => ("BF16", 1600),
        36 => ("TQ1_0", 169),
        37 => ("TQ2_0", 206),
        other => return (format!("FTYPE_{other}"), 800),
    };
    (label.to_owned(), bpw_x100)
}

pub(crate) const fn ggml_type_block_layout(ggml_type: u32) -> Option<(u64, u64)> {
    match ggml_type {
        0 => Some((1, 4)),
        1 | 30 => Some((1, 2)),
        2 | 20 => Some((32, 18)),
        3 => Some((32, 20)),
        6 => Some((32, 22)),
        7 => Some((32, 24)),
        8 => Some((32, 34)),
        9 => Some((32, 36)),
        10 => Some((256, 84)),
        11 | 21 => Some((256, 110)),
        12 => Some((256, 144)),
        13 => Some((256, 176)),
        14 => Some((256, 210)),
        15 => Some((256, 292)),
        16 | 35 => Some((256, 66)),
        17 => Some((256, 74)),
        18 => Some((256, 98)),
        19 => Some((256, 50)),
        22 => Some((256, 82)),
        23 => Some((256, 136)),
        24 => Some((1, 1)),
        25 => Some((1, 2)),
        26 => Some((1, 4)),
        27 | 28 => Some((1, 8)),
        29 => Some((256, 56)),
        34 => Some((256, 54)),
        39 => Some((32, 17)),
        _ => None,
    }
}

pub(crate) fn compute_tensor_byte_size(dims: &[u64], ggml_type: u32) -> Option<u64> {
    let (block_size, type_bytes) = ggml_type_block_layout(ggml_type)?;
    let (&ne0, rest) = dims.split_first()?;
    if ne0 == 0 || !ne0.is_multiple_of(block_size) {
        return None;
    }
    let row_bytes = (ne0 / block_size).checked_mul(type_bytes)?;
    let mut rows = 1_u64;
    for &dim in rest {
        rows = rows.checked_mul(dim)?;
    }
    row_bytes.checked_mul(rows)
}
