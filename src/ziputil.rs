//! Pure Rust shared Stored ZIP packager and IEEE 802.3 CRC-32 helper.
//!
//! Zero external dependencies; compatible with both desktop and `wasm32` targets.

/// Computes IEEE 802.3 CRC-32 (polynomial `0xEDB88320`).
pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xffff_ffff;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xedb8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// Builds an uncompressed (Stored, method=0) ZIP archive from `(path, bytes)` entries.
pub fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();

    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32_ieee(data);
        let size = data.len() as u32;
        let offset = out.len() as u32;

        // Local File Header (0x04034b50)
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method: Stored (0)
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central Directory File Header (0x02014b50)
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes()); // flags
        central.extend_from_slice(&0u16.to_le_bytes()); // method: Stored (0)
        central.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central.extend_from_slice(&0u16.to_le_bytes()); // mod date
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central.extend_from_slice(&0u16.to_le_bytes()); // disk number start
        central.extend_from_slice(&0u16.to_le_bytes()); // internal file attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external file attrs
        central.extend_from_slice(&offset.to_le_bytes()); // local header offset
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    let count = entries.len() as u16;
    out.extend_from_slice(&central);

    // End of Central Directory Record (0x06054b50)
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // central dir start disk
    out.extend_from_slice(&count.to_le_bytes()); // entries on this disk
    out.extend_from_slice(&count.to_le_bytes()); // total entries
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment length

    out
}

fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    bytes
        .get(off..off + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    bytes
        .get(off..off + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Lists entries in a ZIP archive as `(name, uncompressed_size, crc32)`.
pub fn list_zip_entries(zip_bytes: &[u8]) -> Result<Vec<(String, usize, u32)>, String> {
    if zip_bytes.len() < 22 {
        return Err("ZIP 데이터가 너무 짧습니다.".to_string());
    }
    let search_start = zip_bytes.len().saturating_sub(22 + 65_535);
    let mut eocd_off = None;
    let mut i = zip_bytes.len() - 22;
    loop {
        if read_u32_le(zip_bytes, i) == Some(0x0605_4b50) {
            eocd_off = Some(i);
            break;
        }
        if i == search_start {
            break;
        }
        i -= 1;
    }
    let eocd = eocd_off.ok_or_else(|| "ZIP EOCD 시그니처를 찾을 수 없습니다.".to_string())?;
    let total_entries = read_u16_le(zip_bytes, eocd + 10)
        .ok_or_else(|| "ZIP 엔트리 수 파싱 실패".to_string())? as usize;
    let cd_offset = read_u32_le(zip_bytes, eocd + 16)
        .ok_or_else(|| "ZIP Central Directory 오프셋 파싱 실패".to_string())? as usize;

    let mut out = Vec::with_capacity(total_entries);
    let mut pos = cd_offset;
    for _ in 0..total_entries {
        if read_u32_le(zip_bytes, pos) != Some(0x0201_4b50) {
            return Err("잘못된 Central Directory 시그니처입니다.".to_string());
        }
        let crc = read_u32_le(zip_bytes, pos + 16)
            .ok_or_else(|| "CRC-32 파싱 실패".to_string())?;
        let uncomp_size = read_u32_le(zip_bytes, pos + 24)
            .ok_or_else(|| "파일 크기 파싱 실패".to_string())? as usize;
        let name_len = read_u16_le(zip_bytes, pos + 28)
            .ok_or_else(|| "파일명 길이 파싱 실패".to_string())? as usize;
        let extra_len = read_u16_le(zip_bytes, pos + 30)
            .ok_or_else(|| "추가 필드 길이 파싱 실패".to_string())? as usize;
        let comment_len = read_u16_le(zip_bytes, pos + 32)
            .ok_or_else(|| "코멘트 길이 파싱 실패".to_string())? as usize;
        let name_start = pos + 46;
        let name_end = name_start + name_len;
        let name_bytes = zip_bytes
            .get(name_start..name_end)
            .ok_or_else(|| "파일명 범위가 ZIP 크기를 벗어납니다.".to_string())?;
        let name = String::from_utf8_lossy(name_bytes).to_string();
        out.push((name, uncomp_size, crc));
        pos = name_end + extra_len + comment_len;
    }
    Ok(out)
}

/// Extracts all non-directory entries from a ZIP archive into `(name, uncompressed_bytes)`.
/// Supports Stored (method=0) and Deflate (method=8) compression with IEEE CRC-32 verification.
pub fn extract_zip_entries(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    use std::io::Read;

    if data.len() < 22 {
        return Err("ZIP 데이터가 너무 짧습니다.".to_string());
    }
    let search_start = data.len().saturating_sub(22 + 65_535);
    let mut eocd_off = None;
    let mut i = data.len() - 22;
    loop {
        if read_u32_le(data, i) == Some(0x0605_4b50) {
            eocd_off = Some(i);
            break;
        }
        if i == search_start {
            break;
        }
        i -= 1;
    }
    let eocd = eocd_off.ok_or_else(|| "ZIP EOCD 시그니처를 찾을 수 없습니다.".to_string())?;
    let total_entries = read_u16_le(data, eocd + 10)
        .ok_or_else(|| "ZIP 엔트리 수 파싱 실패".to_string())? as usize;
    let cd_offset = read_u32_le(data, eocd + 16)
        .ok_or_else(|| "ZIP Central Directory 오프셋 파싱 실패".to_string())? as usize;

    let mut out = Vec::with_capacity(total_entries);
    let mut pos = cd_offset;
    for _ in 0..total_entries {
        if read_u32_le(data, pos) != Some(0x0201_4b50) {
            return Err("잘못된 Central Directory 시그니처입니다.".to_string());
        }
        let method = read_u16_le(data, pos + 10)
            .ok_or_else(|| "압축 방식 파싱 실패".to_string())?;
        let crc = read_u32_le(data, pos + 16)
            .ok_or_else(|| "CRC-32 파싱 실패".to_string())?;
        let comp_size = read_u32_le(data, pos + 20)
            .ok_or_else(|| "압축 크기 파싱 실패".to_string())? as usize;
        let uncomp_size = read_u32_le(data, pos + 24)
            .ok_or_else(|| "원본 크기 파싱 실패".to_string())? as usize;
        let name_len = read_u16_le(data, pos + 28)
            .ok_or_else(|| "파일명 길이 파싱 실패".to_string())? as usize;
        let extra_len = read_u16_le(data, pos + 30)
            .ok_or_else(|| "추가 필드 길이 파싱 실패".to_string())? as usize;
        let comment_len = read_u16_le(data, pos + 32)
            .ok_or_else(|| "코멘트 길이 파싱 실패".to_string())? as usize;
        let local_offset = read_u32_le(data, pos + 42)
            .ok_or_else(|| "Local Header 오프셋 파싱 실패".to_string())? as usize;

        let name_start = pos + 46;
        let name_end = name_start + name_len;
        let name_bytes = data
            .get(name_start..name_end)
            .ok_or_else(|| "파일명 범위가 ZIP 크기를 벗어납니다.".to_string())?;
        let name = String::from_utf8_lossy(name_bytes).to_string();
        pos = name_end + extra_len + comment_len;

        if name.ends_with('/') || name.ends_with('\\') {
            continue;
        }

        if read_u32_le(data, local_offset) != Some(0x0403_4b50) {
            return Err(format!("잘못된 Local File Header 시그니처: {name}"));
        }
        let lf_name_len = read_u16_le(data, local_offset + 26)
            .ok_or_else(|| "Local 파일명 길이 파싱 실패".to_string())? as usize;
        let lf_extra_len = read_u16_le(data, local_offset + 28)
            .ok_or_else(|| "Local 추가 필드 길이 파싱 실패".to_string())? as usize;
        let data_start = local_offset + 30 + lf_name_len + lf_extra_len;
        let data_end = data_start
            .checked_add(comp_size)
            .ok_or_else(|| "ZIP 데이터 범위 오버플로".to_string())?;
        let compressed = data
            .get(data_start..data_end)
            .ok_or_else(|| format!("데이터 범위가 ZIP 크기를 벗어납니다: {name}"))?;

        let extracted = match method {
            0 => compressed.to_vec(),
            8 => {
                let mut decoder = flate2::read::DeflateDecoder::new(compressed);
                let mut buf = Vec::with_capacity(uncomp_size);
                decoder
                    .read_to_end(&mut buf)
                    .map_err(|e| format!("Deflate 압축 해제 실패 ({name}): {e}"))?;
                buf
            }
            _ => return Err(format!("지원하지 않는 ZIP 압축 방식 ({method}): {name}")),
        };

        let actual_crc = crc32_ieee(&extracted);
        if actual_crc != crc {
            return Err(format!(
                "CRC-32 불일치 ({name}): expected {crc:#010x}, got {actual_crc:#010x}"
            ));
        }

        out.push((name, extracted));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_deflate_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        use flate2::write::DeflateEncoder;
        use flate2::Compression;
        use std::io::Write;

        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data) in entries {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data).expect("deflate write");
            let comp = enc.finish().expect("deflate finish");
            let name_bytes = name.as_bytes();
            let crc = crc32_ieee(data);
            let comp_size = comp.len() as u32;
            let uncomp_size = data.len() as u32;
            let offset = out.len() as u32;

            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&8u16.to_le_bytes()); // Deflate
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&comp_size.to_le_bytes());
            out.extend_from_slice(&uncomp_size.to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&comp);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&8u16.to_le_bytes()); // Deflate
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&comp_size.to_le_bytes());
            central.extend_from_slice(&uncomp_size.to_le_bytes());
            central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        let count = entries.len() as u16;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn extract_stored_zip_roundtrip() {
        let a = b"hello planbom".as_slice();
        let b = b"{\"score\":98.5}".as_slice();
        let zip = build_stored_zip(&[("readme.txt", a), ("meta/score.json", b)]);
        let extracted = extract_zip_entries(&zip).expect("extract stored zip");
        assert_eq!(extracted.len(), 2);
        assert_eq!(extracted[0], ("readme.txt".to_string(), a.to_vec()));
        assert_eq!(extracted[1], ("meta/score.json".to_string(), b.to_vec()));
    }

    #[test]
    fn extract_deflate_zip_roundtrip() {
        let a = b"BCF 2.1 deflated markup content repeated repeated repeated".as_slice();
        let b = b"{\"cobie\":\"2.4\"}".as_slice();
        let zip = build_deflate_zip(&[("topic/markup.bcf", a), ("cobie.json", b)]);
        let extracted = extract_zip_entries(&zip).expect("extract deflate zip");
        assert_eq!(extracted.len(), 2);
        assert_eq!(extracted[0], ("topic/markup.bcf".to_string(), a.to_vec()));
        assert_eq!(extracted[1], ("cobie.json".to_string(), b.to_vec()));
    }

    #[test]
    fn crc32_matches_known_vector() {
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32_ieee(b""), 0x0000_0000);
    }

    #[test]
    fn build_and_list_multi_file_zip_roundtrip() {
        let a = b"hello planbom".as_slice();
        let b = b"{\"score\":98.5}".as_slice();
        let c = b"col1,col2\n1,2\n".as_slice();
        let zip = build_stored_zip(&[
            ("readme.txt", a),
            ("meta/score.json", b),
            ("table.csv", c),
        ]);
        let entries = list_zip_entries(&zip).expect("list zip entries");
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0], ("readme.txt".to_string(), a.len(), crc32_ieee(a)));
        assert_eq!(entries[1], ("meta/score.json".to_string(), b.len(), crc32_ieee(b)));
        assert_eq!(entries[2], ("table.csv".to_string(), c.len(), crc32_ieee(c)));
    }

    #[test]
    fn list_zip_rejects_invalid_bytes() {
        assert!(list_zip_entries(b"not a zip").is_err());
        assert!(list_zip_entries(&[0u8; 32]).is_err());
    }
}
