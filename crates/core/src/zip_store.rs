//! 无依赖 ZIP（STORE 不压缩）打包器：用于整库导出的可选 ZIP 产物。
//!
//! 只服务可选导出：流式读取源文件，不把整文件读入内存；超过 ZIP32 兼容上限时明确报错。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::sync_manifest::SyncEntry;

const LOCAL_SIG: u32 = 0x0403_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const EOCD_SIG: u32 = 0x0605_4b50;
const FLAG_UTF8: u16 = 0x0800;
const METHOD_STORE: u16 = 0;
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = 0x0021; // 1980-01-01
const CHUNK: usize = 2 * 1024 * 1024;

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

const CRC_TABLE: [u32; 256] = crc_table();

fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for byte in data {
        crc = CRC_TABLE[((crc ^ *byte as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc
}

struct CentralRecord {
    name: String,
    crc: u32,
    size: u32,
    offset: u32,
}

fn write_u16(out: &mut File, value: u16) -> std::io::Result<()> {
    out.write_all(&value.to_le_bytes())
}

fn write_u32(out: &mut File, value: u32) -> std::io::Result<()> {
    out.write_all(&value.to_le_bytes())
}

/// 把 `entries` 指出的文件按相对路径写入一个 STORE ZIP（`zip_path` 会先截断创建）。
pub(crate) fn write_zip_from_dir(
    root: &Path,
    entries: &[SyncEntry],
    zip_path: &Path,
) -> Result<(), String> {
    if entries.len() > u16::MAX as usize {
        return Err("导出文件数超过 ZIP 兼容上限，请关闭 ZIP 选项".to_string());
    }
    let mut out = File::create(zip_path).map_err(|error| format!("创建 ZIP 失败：{error}"))?;
    let mut records: Vec<CentralRecord> = Vec::with_capacity(entries.len());
    let mut buffer = vec![0u8; CHUNK];
    for entry in entries {
        let offset = out
            .stream_position()
            .map_err(|error| format!("ZIP 写入失败：{error}"))?;
        if offset > u32::MAX as u64 || entry.bytes > u32::MAX as u64 {
            return Err("导出内容超过 ZIP32 体积上限，请关闭 ZIP 选项".to_string());
        }
        let name_bytes = entry.path.as_bytes();
        if name_bytes.len() > u16::MAX as usize {
            return Err("导出文件路径过长，无法写入 ZIP".to_string());
        }
        // 本地文件头（crc 与尺寸先占位，写完后回填）。
        write_u32(&mut out, LOCAL_SIG).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, 20).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, FLAG_UTF8).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, METHOD_STORE).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, DOS_TIME).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, DOS_DATE).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u32(&mut out, 0).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u32(&mut out, entry.bytes as u32).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u32(&mut out, entry.bytes as u32).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, name_bytes.len() as u16).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, 0).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        out.write_all(name_bytes)
            .map_err(|e| format!("ZIP 写入失败：{e}"))?;

        let mut source = File::open(root.join(&entry.path))
            .map_err(|error| format!("读取 {} 失败：{error}", entry.path))?;
        let mut crc = 0xFFFF_FFFFu32;
        let mut written = 0u64;
        loop {
            let read = source
                .read(&mut buffer)
                .map_err(|error| format!("读取 {} 失败：{error}", entry.path))?;
            if read == 0 {
                break;
            }
            crc = crc32_update(crc, &buffer[..read]);
            out.write_all(&buffer[..read])
                .map_err(|e| format!("ZIP 写入失败：{e}"))?;
            written += read as u64;
        }
        if written != entry.bytes {
            return Err(format!("文件 {} 在打包期间发生变化", entry.path));
        }
        let crc = !crc;
        let end = out
            .stream_position()
            .map_err(|error| format!("ZIP 写入失败：{error}"))?;
        out.seek(SeekFrom::Start(offset + 14))
            .map_err(|error| format!("ZIP 回填失败：{error}"))?;
        write_u32(&mut out, crc).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u32(&mut out, entry.bytes as u32).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u32(&mut out, entry.bytes as u32).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        out.seek(SeekFrom::Start(end))
            .map_err(|error| format!("ZIP 回填失败：{error}"))?;
        records.push(CentralRecord {
            name: entry.path.clone(),
            crc,
            size: entry.bytes as u32,
            offset: offset as u32,
        });
    }
    let central_offset = out
        .stream_position()
        .map_err(|error| format!("ZIP 写入失败：{error}"))?;
    for record in &records {
        let name_bytes = record.name.as_bytes();
        write_u32(&mut out, CENTRAL_SIG).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, 20).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, 20).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, FLAG_UTF8).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, METHOD_STORE).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, DOS_TIME).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, DOS_DATE).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u32(&mut out, record.crc).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u32(&mut out, record.size).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u32(&mut out, record.size).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, name_bytes.len() as u16).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, 0).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, 0).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, 0).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u16(&mut out, 0).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u32(&mut out, 0).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        write_u32(&mut out, record.offset).map_err(|e| format!("ZIP 写入失败：{e}"))?;
        out.write_all(name_bytes)
            .map_err(|e| format!("ZIP 写入失败：{e}"))?;
    }
    let central_end = out
        .stream_position()
        .map_err(|error| format!("ZIP 写入失败：{error}"))?;
    let central_size = central_end - central_offset;
    if central_offset > u32::MAX as u64 || central_size > u32::MAX as u64 {
        return Err("导出内容超过 ZIP32 体积上限，请关闭 ZIP 选项".to_string());
    }
    write_u32(&mut out, EOCD_SIG).map_err(|e| format!("ZIP 写入失败：{e}"))?;
    write_u16(&mut out, 0).map_err(|e| format!("ZIP 写入失败：{e}"))?;
    write_u16(&mut out, 0).map_err(|e| format!("ZIP 写入失败：{e}"))?;
    write_u16(&mut out, records.len() as u16).map_err(|e| format!("ZIP 写入失败：{e}"))?;
    write_u16(&mut out, records.len() as u16).map_err(|e| format!("ZIP 写入失败：{e}"))?;
    write_u32(&mut out, central_size as u32).map_err(|e| format!("ZIP 写入失败：{e}"))?;
    write_u32(&mut out, central_offset as u32).map_err(|e| format!("ZIP 写入失败：{e}"))?;
    write_u16(&mut out, 0).map_err(|e| format!("ZIP 写入失败：{e}"))?;
    out.sync_all().map_err(|error| format!("ZIP 写入失败：{error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn read_u16(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }
    fn read_u32(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    #[test]
    fn store_zip_contains_entries_with_matching_crc_and_bytes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"hello zip").unwrap();
        fs::create_dir_all(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub/中文.bin"), [1u8, 2, 3, 4, 5]).unwrap();
        let entries = crate::sync_manifest::scan_tree(dir.path()).unwrap();
        let zip_path = dir.path().join("out.zip");
        write_zip_from_dir(dir.path(), &entries, &zip_path).unwrap();
        let bytes = fs::read(&zip_path).unwrap();
        assert_eq!(read_u32(&bytes, 0), LOCAL_SIG);
        let eocd = bytes.len() - 22;
        assert_eq!(read_u32(&bytes, eocd), EOCD_SIG);
        assert_eq!(read_u16(&bytes, eocd + 10) as usize, entries.len());
        let cd_offset = read_u32(&bytes, eocd + 16) as usize;
        let mut cursor = cd_offset;
        let mut found = Vec::new();
        for _ in 0..entries.len() {
            assert_eq!(read_u32(&bytes, cursor), CENTRAL_SIG);
            let crc = read_u32(&bytes, cursor + 16);
            let size = read_u32(&bytes, cursor + 24) as usize;
            let name_len = read_u16(&bytes, cursor + 28) as usize;
            let local = read_u32(&bytes, cursor + 42) as usize;
            let name = String::from_utf8(bytes[cursor + 46..cursor + 46 + name_len].to_vec()).unwrap();
            assert_eq!(read_u32(&bytes, local), LOCAL_SIG);
            let data_start = local + 30 + name_len;
            let data = &bytes[data_start..data_start + size];
            let mut crc_state = 0xFFFF_FFFFu32;
            crc_state = crc32_update(crc_state, data);
            assert_eq!(!crc_state, crc, "crc mismatch for {name}");
            found.push((name, data.to_vec()));
            cursor += 46 + name_len;
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(found[0].0, "a.txt");
        assert_eq!(found[0].1, b"hello zip");
        assert_eq!(found[1].0, "sub/中文.bin");
        assert_eq!(found[1].1, vec![1u8, 2, 3, 4, 5]);
    }
}
