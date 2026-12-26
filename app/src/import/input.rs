use super::{LIMIT, Report, Source, parse_source};
use std::{fs::File, io::Read, path::Path};
use veyra_i18n::tr;
use zeroize::Zeroizing;

fn msg_encoding() -> &'static str {
    tr!("Сохраните файл в UTF-8 или UTF-16 с BOM")
}
fn msg_size() -> &'static str {
    tr!("Выберите обычный файл до 4 МиБ")
}

pub fn read_source(path: &Path, source: Source) -> Result<Report, String> {
    let file = File::open(path).map_err(|_| tr!("Не удалось открыть файл импорта"))?;
    let size = file.metadata().map_err(|_| msg_size())?;
    if !size.is_file() || size.len() > LIMIT as u64 {
        return Err(msg_size().into());
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(LIMIT + 1));
    file.take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| tr!("Не удалось прочитать файл импорта"))?;
    if bytes.len() > LIMIT {
        return Err(msg_size().into());
    }
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        if !bytes.len().is_multiple_of(2) {
            return Err(msg_encoding().into());
        }
        let decode = if bytes[0] == 0xff {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        };
        let units = bytes[2..].chunks_exact(2).map(|p| decode([p[0], p[1]]));
        return from_wide(units, bytes.len() / 2, source);
    }
    match std::str::from_utf8(&bytes) {
        Ok(input) => parse_source(input, source),
        Err(_) if source == Source::Moba && !bytes.starts_with(b"\xef\xbb\xbf") => ansi(&bytes),
        Err(_) => Err(msg_encoding().into()),
    }
}

fn from_wide(
    units: impl Iterator<Item = u16>,
    len: usize,
    source: Source,
) -> Result<Report, String> {
    let mut input = Zeroizing::new(String::with_capacity(len * 3));
    for c in char::decode_utf16(units) {
        input.push(c.map_err(|_| msg_encoding())?);
    }
    parse_source(&input, source)
}

fn ansi(bytes: &[u8]) -> Result<Report, String> {
    // MobaXterm's legacy exports follow the Windows ANSI code page.
    use windows::Win32::Globalization::{GetACP, MB_ERR_INVALID_CHARS, MultiByteToWideChar};
    let mut buffer = Zeroizing::new(vec![0u16; bytes.len()]);
    let cp = unsafe { GetACP() };
    let n = unsafe { MultiByteToWideChar(cp, MB_ERR_INVALID_CHARS, bytes, Some(&mut buffer)) };
    if n <= 0 {
        return Err(msg_encoding().into());
    }
    let mut report = from_wide(
        buffer[..n as usize].iter().copied(),
        n as usize,
        Source::Moba,
    )?;
    report.issues.insert(
        0,
        tr!(format!(
            "Использована кодировка Windows {cp}. Проверьте имена и группы."
        )),
    );
    Ok(report)
}
