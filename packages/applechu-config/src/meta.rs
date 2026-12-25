pub const CONFIG_META_MAGIC: &[u8; 16] = b"APPLECHU_META_V2";
pub const CONFIG_META_VERSION: u32 = 2;
pub const CONFIG_META_HEADER_LEN: usize = 56;
pub const CONFIG_META_JSON: &str = include_str!(concat!(env!("OUT_DIR"), "/config_meta.json"));
pub const CONFIG_META_BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/config_meta.bin"));
pub const CONFIG_META_LEN: usize = CONFIG_META_BLOB.len();
#[used]
pub static CONFIG_META_ARRAY: [u8; CONFIG_META_LEN] =
    *CONFIG_META_BLOB.first_chunk::<CONFIG_META_LEN>().unwrap();

const MAX_CONFIG_META_LEN: usize = 4 * 1024 * 1024;

/// 静态扫描并校验二进制内的 `APPLECHU_META_V2` 容器，不加载 DLL 以免触发 DllMain
pub fn extract_config_meta_from_bytes(bytes: &[u8]) -> Option<String> {
    let mut offset = 0;
    while offset + CONFIG_META_HEADER_LEN <= bytes.len() {
        let rel = bytes[offset..]
            .windows(CONFIG_META_MAGIC.len())
            .position(|window| window == CONFIG_META_MAGIC)?;
        let start = offset + rel;
        if start + CONFIG_META_HEADER_LEN > bytes.len() {
            return None;
        }
        let header = &bytes[start..start + CONFIG_META_HEADER_LEN];
        let version = u32::from_le_bytes(header[16..20].try_into().ok()?);
        let payload_len = u32::from_le_bytes(header[20..24].try_into().ok()?) as usize;
        if version == CONFIG_META_VERSION && payload_len > 0 && payload_len <= MAX_CONFIG_META_LEN {
            let payload_start = start + CONFIG_META_HEADER_LEN;
            if let Some(payload_end) = payload_start.checked_add(payload_len) {
                if payload_end <= bytes.len() {
                    let payload = &bytes[payload_start..payload_end];
                    let expected_hash = &header[24..56];
                    if sha256(payload) == expected_hash {
                        if let Ok(text) = std::str::from_utf8(payload) {
                            return Some(text.to_owned());
                        }
                    }
                }
            }
        }
        offset = start + CONFIG_META_MAGIC.len();
    }
    None
}

pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];

    let mut state: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut out = [0u8; 32];
    for (idx, word) in state.iter().enumerate() {
        out[idx * 4..idx * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}
