const SBOXES: [[[u8; 16]; 4]; 8] = [
    [
        [14, 4, 13, 1, 2, 15, 11, 8, 3, 10, 6, 12, 5, 9, 0, 7],
        [0, 15, 7, 4, 14, 2, 13, 1, 10, 6, 12, 11, 9, 5, 3, 8],
        [4, 1, 14, 8, 13, 6, 2, 11, 15, 12, 9, 7, 3, 10, 5, 0],
        [15, 12, 8, 2, 4, 9, 1, 7, 5, 11, 3, 14, 10, 0, 6, 13],
    ],
    [
        [15, 1, 8, 14, 6, 11, 3, 4, 9, 7, 2, 13, 12, 0, 5, 10],
        [3, 13, 4, 7, 15, 2, 8, 14, 12, 0, 1, 10, 6, 9, 11, 5],
        [0, 14, 7, 11, 10, 4, 13, 1, 5, 8, 12, 6, 9, 3, 2, 15],
        [13, 8, 10, 1, 3, 15, 4, 2, 11, 6, 7, 12, 0, 5, 14, 9],
    ],
    [
        [10, 0, 9, 14, 6, 3, 15, 5, 1, 13, 12, 7, 11, 4, 2, 8],
        [13, 7, 0, 9, 3, 4, 6, 10, 2, 8, 5, 14, 12, 11, 15, 1],
        [13, 6, 4, 9, 8, 15, 3, 0, 11, 1, 2, 12, 5, 10, 14, 7],
        [1, 10, 13, 0, 6, 9, 8, 7, 4, 15, 14, 3, 11, 5, 2, 12],
    ],
    [
        [7, 13, 14, 3, 0, 6, 9, 10, 1, 2, 8, 5, 11, 12, 4, 15],
        [13, 8, 11, 5, 6, 15, 0, 3, 4, 7, 2, 12, 1, 10, 14, 9],
        [10, 6, 9, 0, 12, 11, 7, 13, 15, 1, 3, 14, 5, 2, 8, 4],
        [3, 15, 0, 6, 10, 1, 13, 8, 9, 4, 5, 11, 12, 7, 2, 14],
    ],
    [
        [2, 12, 4, 1, 7, 10, 11, 6, 8, 5, 3, 15, 13, 0, 14, 9],
        [14, 11, 2, 12, 4, 7, 13, 1, 5, 0, 15, 10, 3, 9, 8, 6],
        [4, 2, 1, 11, 10, 13, 7, 8, 15, 9, 12, 5, 6, 3, 0, 14],
        [11, 8, 12, 7, 1, 14, 2, 13, 6, 15, 0, 9, 10, 4, 5, 3],
    ],
    [
        [12, 1, 10, 15, 9, 2, 6, 8, 0, 13, 3, 4, 14, 7, 5, 11],
        [10, 15, 4, 2, 7, 12, 9, 5, 6, 1, 13, 14, 0, 11, 3, 8],
        [9, 14, 15, 5, 2, 8, 12, 3, 7, 0, 4, 10, 1, 13, 11, 6],
        [4, 3, 2, 12, 9, 5, 15, 10, 11, 14, 1, 7, 6, 0, 8, 13],
    ],
    [
        [4, 11, 2, 14, 15, 0, 8, 13, 3, 12, 9, 7, 5, 10, 6, 1],
        [13, 0, 11, 7, 4, 9, 1, 10, 14, 3, 5, 12, 2, 15, 8, 6],
        [1, 4, 11, 13, 12, 3, 7, 14, 10, 15, 6, 8, 0, 5, 9, 2],
        [6, 11, 13, 8, 1, 4, 10, 7, 9, 5, 0, 15, 14, 2, 3, 12],
    ],
    [
        [13, 2, 8, 4, 6, 15, 11, 1, 10, 9, 3, 14, 5, 0, 12, 7],
        [1, 15, 13, 8, 10, 3, 7, 4, 12, 5, 6, 11, 0, 14, 9, 2],
        [7, 11, 4, 1, 9, 12, 14, 2, 0, 6, 10, 13, 15, 3, 5, 8],
        [2, 1, 14, 7, 4, 10, 8, 13, 15, 12, 9, 0, 3, 5, 6, 11],
    ],
];

const P_SOURCE: [usize; 32] = [
    15, 6, 19, 20, 28, 11, 27, 16, 0, 14, 22, 25, 4, 17, 30, 9, 1, 7, 23, 13, 31, 26, 2, 8, 18, 12,
    29, 5, 21, 10, 3, 24,
];

const FP_SOURCE: [usize; 64] = [
    39, 7, 47, 15, 55, 23, 63, 31, 38, 6, 46, 14, 54, 22, 62, 30, 37, 5, 45, 13, 53, 21, 61, 29,
    36, 4, 44, 12, 52, 20, 60, 28, 35, 3, 43, 11, 51, 19, 59, 27, 34, 2, 42, 10, 50, 18, 58, 26,
    33, 1, 41, 9, 49, 17, 57, 25, 32, 0, 40, 8, 48, 16, 56, 24,
];

const KEY_LOOP: [usize; 16] = [1, 1, 2, 2, 2, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 1];

const PC2: [usize; 48] = [
    13, 16, 10, 23, 0, 4, 2, 27, 14, 5, 20, 9, 22, 18, 11, 3, 25, 7, 15, 6, 26, 19, 12, 1, 40, 51,
    30, 36, 46, 54, 29, 39, 50, 44, 32, 47, 43, 48, 38, 55, 33, 52, 45, 41, 49, 35, 28, 31,
];

const HEX: &[u8; 16] = b"0123456789ABCDEF";

pub fn encrypt_password(password: &str) -> String {
    let hex = str_enc(password, "this", "password", "is");
    base64::Engine::encode(&base64::engine::general_purpose::STANDARD, hex.as_bytes())
}

pub fn str_enc(data: &str, first_key: &str, second_key: &str, third_key: &str) -> String {
    let first = key_bytes(first_key);
    let second = key_bytes(second_key);
    let third = key_bytes(third_key);
    let chars: Vec<char> = data.chars().collect();
    let mut out = String::new();
    if chars.is_empty() {
        return out;
    }
    if chars.len() < 4 {
        out.push_str(&encrypt_chunk(&chars, &first, &second, &third));
        return out;
    }
    let chunks = chars.len() / 4;
    for i in 0..chunks {
        out.push_str(&encrypt_chunk(
            &chars[i * 4..i * 4 + 4],
            &first,
            &second,
            &third,
        ));
    }
    if chars.len() % 4 > 0 {
        out.push_str(&encrypt_chunk(
            &chars[chunks * 4..],
            &first,
            &second,
            &third,
        ));
    }
    out
}

fn encrypt_chunk(
    chunk: &[char],
    first: &[[u8; 64]],
    second: &[[u8; 64]],
    third: &[[u8; 64]],
) -> String {
    let mut bits = str_to_bt(chunk);
    for key in first {
        bits = enc(bits, key);
    }
    for key in second {
        bits = enc(bits, key);
    }
    for key in third {
        bits = enc(bits, key);
    }
    bt64_to_hex(&bits)
}

fn key_bytes(key: &str) -> Vec<[u8; 64]> {
    let chars: Vec<char> = key.chars().collect();
    let mut out = Vec::new();
    let chunks = chars.len() / 4;
    for i in 0..chunks {
        out.push(str_to_bt(&chars[i * 4..i * 4 + 4]));
    }
    if chars.len() % 4 > 0 {
        out.push(str_to_bt(&chars[chunks * 4..]));
    }
    out
}

fn str_to_bt(chars: &[char]) -> [u8; 64] {
    let mut bits = [0u8; 64];
    let len = chars.len().min(4);
    for i in 0..len {
        let code = chars[i] as u32;
        for j in 0..16 {
            bits[16 * i + j] = ((code / (1 << (15 - j))) % 2) as u8;
        }
    }
    bits
}

fn enc(data: [u8; 64], key: &[u8; 64]) -> [u8; 64] {
    let keys = generate_keys(key);
    let ip = init_permute(&data);
    let mut left = [0u8; 32];
    let mut right = [0u8; 32];
    left.copy_from_slice(&ip[..32]);
    right.copy_from_slice(&ip[32..]);
    for round_key in keys {
        let temp_left = right;
        let mixed = xor32(
            &p_permute(&s_box_permute(&xor48(&expand_permute(&right), &round_key))),
            &left,
        );
        left = temp_left;
        right = mixed;
    }
    let mut combined = [0u8; 64];
    combined[..32].copy_from_slice(&right);
    combined[32..].copy_from_slice(&left);
    finally_permute(&combined)
}

fn generate_keys(key_byte: &[u8; 64]) -> [[u8; 48]; 16] {
    let mut key = [0u8; 56];
    for i in 0..7 {
        for j in 0..8 {
            key[i * 8 + j] = key_byte[8 * (7 - j) + i];
        }
    }
    let mut keys = [[0u8; 48]; 16];
    for i in 0..16 {
        for _ in 0..KEY_LOOP[i] {
            let left = key[0];
            let right = key[28];
            for k in 0..27 {
                key[k] = key[k + 1];
                key[28 + k] = key[29 + k];
            }
            key[27] = left;
            key[55] = right;
        }
        for (dst, src) in PC2.iter().enumerate() {
            keys[i][dst] = key[*src];
        }
    }
    keys
}

fn init_permute(data: &[u8; 64]) -> [u8; 64] {
    let mut out = [0u8; 64];
    let mut m = 1;
    let mut n = 0;
    for i in 0..4 {
        let mut k = 0;
        for j in (0..8).rev() {
            out[i * 8 + k] = data[j * 8 + m];
            out[i * 8 + k + 32] = data[j * 8 + n];
            k += 1;
        }
        m += 2;
        n += 2;
    }
    out
}

fn expand_permute(right: &[u8; 32]) -> [u8; 48] {
    let mut out = [0u8; 48];
    for i in 0..8 {
        out[i * 6] = if i == 0 { right[31] } else { right[i * 4 - 1] };
        out[i * 6 + 1] = right[i * 4];
        out[i * 6 + 2] = right[i * 4 + 1];
        out[i * 6 + 3] = right[i * 4 + 2];
        out[i * 6 + 4] = right[i * 4 + 3];
        out[i * 6 + 5] = if i == 7 { right[0] } else { right[i * 4 + 4] };
    }
    out
}

fn s_box_permute(data: &[u8; 48]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for m in 0..8 {
        let row = (data[m * 6] * 2 + data[m * 6 + 5]) as usize;
        let col =
            (data[m * 6 + 1] * 8 + data[m * 6 + 2] * 4 + data[m * 6 + 3] * 2 + data[m * 6 + 4])
                as usize;
        let val = SBOXES[m][row][col];
        out[m * 4] = (val >> 3) & 1;
        out[m * 4 + 1] = (val >> 2) & 1;
        out[m * 4 + 2] = (val >> 1) & 1;
        out[m * 4 + 3] = val & 1;
    }
    out
}

fn p_permute(data: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (dst, src) in P_SOURCE.iter().enumerate() {
        out[dst] = data[*src];
    }
    out
}

fn finally_permute(data: &[u8; 64]) -> [u8; 64] {
    let mut out = [0u8; 64];
    for (dst, src) in FP_SOURCE.iter().enumerate() {
        out[dst] = data[*src];
    }
    out
}

fn xor32(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = a[i] ^ b[i];
    }
    out
}

fn xor48(a: &[u8; 48], b: &[u8; 48]) -> [u8; 48] {
    let mut out = [0u8; 48];
    for i in 0..48 {
        out[i] = a[i] ^ b[i];
    }
    out
}

fn bt64_to_hex(bits: &[u8; 64]) -> String {
    let mut out = String::with_capacity(16);
    for i in 0..16 {
        let nibble = bits[i * 4] * 8 + bits[i * 4 + 1] * 4 + bits[i * 4 + 2] * 2 + bits[i * 4 + 3];
        out.push(HEX[nibble as usize] as char);
    }
    out
}
