//! 布局来源：https://www.voidtools.com/Everything-SDK.zip 中 Everything_IPC.h。
//! DWORD 均为 little-endian，QUERY2/LIST2/ITEM2 以 pack(1) 编码；不强转消息缓冲区。

use super::ipc::{RawFile, RawPage};
use super::FileSearchRequest;

pub(super) const QUERY2_W: usize = 18;
pub(super) const MAX_BUFFER_BYTES: usize = 16 * 1024 * 1024;
pub(super) const REQUEST_FLAGS: u32 = 4 | 16 | 64;
const LIST_HEADER_BYTES: usize = 20;
const ITEM_BYTES: usize = 8;
const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;

pub(super) fn requested_sort(request: &FileSearchRequest) -> u32 {
    match request.sort.as_str() {
        "modified" => 14,
        "size" => 6,
        _ => 1,
    }
}

pub(super) fn query_bytes(
    request: &FileSearchRequest,
    hwnd: u32,
    reply_id: u32,
) -> Result<Vec<u8>, String> {
    let search = literal_query(request)?;
    let mut bytes = Vec::with_capacity(28 + search.len() * 2 + 2);
    // MATCHPATH=4；全局 REGEX=8 会关闭分类搜索语法，因此只使用局部 path:regex。
    for value in [
        hwnd,
        reply_id,
        4,
        request.offset,
        request.limit,
        REQUEST_FLAGS,
        requested_sort(request),
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for unit in search.encode_utf16().chain(std::iter::once(0)) {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    Ok(bytes)
}

fn literal_query(request: &FileSearchRequest) -> Result<String, String> {
    request.validate()?;
    if request.query.trim().is_empty() {
        return Err("请输入文件或文件夹名称".into());
    }
    // 每个用户字符都编码为 PCRE Unicode 码点，冒号、引号及其他操作符不会进入解析器。
    // 此表达式已在 Everything 1.4.1 的官方 IPC 接口只读验证；不会触发 content: 扫描。
    let query = request.query.trim();
    let words: Vec<_> = query.split_whitespace().collect();
    let terms = if !query.contains(['\\', '/', ':']) && (2..=8).contains(&words.len()) {
        words
    } else {
        vec![query]
    };
    let expressions: Vec<_> = terms
        .into_iter()
        .map(|term| {
            let pattern: String = term
                .chars()
                .map(|character| format!("\\x{{{:x}}}", character as u32))
                .collect();
            format!("path:regex:\"{pattern}\"")
        })
        .collect();
    Ok(format!("{}: {}", request.category, expressions.join(" ")))
}

pub(super) fn parse_reply(bytes: &[u8], request: &FileSearchRequest) -> Result<RawPage, String> {
    if bytes.len() < LIST_HEADER_BYTES || bytes.len() > MAX_BUFFER_BYTES {
        return Err(invalid());
    }
    let total = read32(bytes, 0)?;
    let count = read32(bytes, 4)?;
    let offset = read32(bytes, 8)?;
    let flags = read32(bytes, 12)?;
    let sort = read32(bytes, 16)?;
    if count > request.limit
        || offset != request.offset
        || flags & !0x7f != 0
        || (flags & 4 == 0 && flags & 3 != 3)
        || (count != 0
            && offset
                .checked_add(count)
                .map(|end| end > total)
                .unwrap_or(true))
    {
        return Err(invalid());
    }
    let table_end = LIST_HEADER_BYTES
        .checked_add(
            (count as usize)
                .checked_mul(ITEM_BYTES)
                .ok_or_else(invalid)?,
        )
        .ok_or_else(invalid)?;
    if table_end > bytes.len() {
        return Err(invalid());
    }
    let mut items = Vec::with_capacity(count as usize);
    let mut spans = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        let row = LIST_HEADER_BYTES + index * ITEM_BYTES;
        let item_flags = read32(bytes, row)?;
        let start = read32(bytes, row + 4)? as usize;
        if item_flags & !3 != 0 || start < table_end || start >= bytes.len() {
            return Err(invalid());
        }
        let kind = if item_flags & 3 != 0 {
            "folder"
        } else {
            "file"
        };
        if kind != request.category {
            return Err(invalid());
        }
        let mut cursor = start;
        let name = if flags & 1 != 0 {
            Some(read_string(bytes, &mut cursor)?)
        } else {
            None
        };
        let parent = if flags & 2 != 0 {
            Some(read_string(bytes, &mut cursor)?)
        } else {
            None
        };
        let full_path = if flags & 4 != 0 {
            Some(read_string(bytes, &mut cursor)?)
        } else {
            None
        };
        if flags & 8 != 0 {
            let _ = read_string(bytes, &mut cursor)?;
        }
        let size = if flags & 16 != 0 {
            let value = read64(bytes, &mut cursor)?;
            if value <= i64::MAX as u64 {
                Some(value)
            } else {
                None
            }
        } else {
            None
        };
        if flags & 32 != 0 {
            let _ = read64(bytes, &mut cursor)?;
        }
        let modified = if flags & 64 != 0 {
            filetime_ms(read64(bytes, &mut cursor)?)
        } else {
            None
        };
        let mut path = match full_path {
            Some(path) => path,
            None => {
                let mut parent = parent.ok_or_else(invalid)?;
                if !parent.ends_with('\\') {
                    parent.push('\\');
                }
                parent.push_str(&name.ok_or_else(invalid)?);
                parent
            }
        };
        // ITEM2 的 drive/root 位明确表示卷根，裸盘符须使用根路径语义。
        if item_flags & 2 != 0
            && path.len() == 2
            && path.as_bytes()[0].is_ascii_alphabetic()
            && path.as_bytes()[1] == b':'
        {
            path.push('\\');
        }
        if path.is_empty() {
            return Err(invalid());
        }
        spans.push((start, cursor));
        items.push(RawFile {
            path,
            kind: kind.into(),
            size,
            modified,
        });
    }
    spans.sort_unstable_by_key(|span| span.0);
    if spans.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return Err(invalid());
    }
    Ok(RawPage {
        items,
        total,
        offset,
        sort_applied: sort == requested_sort(request),
    })
}

fn read32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let end = offset.checked_add(4).ok_or_else(invalid)?;
    let value = bytes.get(offset..end).ok_or_else(invalid)?;
    Ok(u32::from_le_bytes(value.try_into().map_err(|_| invalid())?))
}
fn read64(bytes: &[u8], cursor: &mut usize) -> Result<u64, String> {
    let end = cursor.checked_add(8).ok_or_else(invalid)?;
    let value = bytes.get(*cursor..end).ok_or_else(invalid)?;
    *cursor = end;
    Ok(u64::from_le_bytes(value.try_into().map_err(|_| invalid())?))
}
fn read_string(bytes: &[u8], cursor: &mut usize) -> Result<String, String> {
    let length = read32(bytes, *cursor)? as usize;
    if length > 32767 {
        return Err(invalid());
    }
    *cursor = cursor.checked_add(4).ok_or_else(invalid)?;
    let encoded_length = length
        .checked_add(1)
        .and_then(|length| length.checked_mul(2))
        .ok_or_else(invalid)?;
    let end = cursor.checked_add(encoded_length).ok_or_else(invalid)?;
    let encoded = bytes.get(*cursor..end).ok_or_else(invalid)?;
    if encoded[encoded.len() - 2..] != [0, 0] {
        return Err(invalid());
    }
    let units: Vec<u16> = encoded[..encoded.len() - 2]
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    if units.contains(&0) {
        return Err(invalid());
    }
    *cursor = end;
    String::from_utf16(&units).map_err(|_| invalid())
}
fn filetime_ms(value: u64) -> Option<u64> {
    if value == u64::MAX {
        return None;
    }
    value
        .checked_sub(FILETIME_UNIX_EPOCH)
        .map(|value| value / 10_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multiple_keywords_are_literal_and_full_paths_keep_spaces() {
        let mut value = request();
        value.query = "report annual".into();
        assert_eq!(
            literal_query(&value)
                .unwrap()
                .matches("path:regex:")
                .count(),
            2
        );
        value.query = "C:\\Folder With Spaces\\file.txt".into();
        assert_eq!(
            literal_query(&value)
                .unwrap()
                .matches("path:regex:")
                .count(),
            1
        );
        value.query = "content:secret".into();
        let query = literal_query(&value).unwrap();
        assert!(!query.contains("content:"));
        assert!(query.contains("\\x{3a}"));
    }

    fn request() -> FileSearchRequest {
        FileSearchRequest {
            scope: "all".into(),
            query: String::new(),
            category: "file".into(),
            offset: 0,
            limit: 2,
            sort: "name".into(),
            request_id: 9,
        }
    }

    fn string(value: &str) -> Vec<u8> {
        let units: Vec<_> = value.encode_utf16().collect();
        let mut bytes = (units.len() as u32).to_le_bytes().to_vec();
        for unit in units.into_iter().chain(std::iter::once(0)) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    fn reply(flags: u32, sort: u32, total: u32, offset: u32, rows: Vec<(u32, Vec<u8>)>) -> Vec<u8> {
        let mut bytes = Vec::new();
        for value in [total, rows.len() as u32, offset, flags, sort] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let mut next = LIST_HEADER_BYTES + ITEM_BYTES * rows.len();
        for (flags, data) in &rows {
            bytes.extend_from_slice(&flags.to_le_bytes());
            bytes.extend_from_slice(&(next as u32).to_le_bytes());
            next += data.len();
        }
        for (_, data) in rows {
            bytes.extend_from_slice(&data);
        }
        bytes
    }

    #[test]
    fn counted_unicode_and_unaligned_metadata_are_read_without_casting() {
        let mut row = string("D:\\资料\\😀.txt");
        row.extend_from_slice(&0u64.to_le_bytes());
        row.extend_from_slice(&(FILETIME_UNIX_EPOCH + 1_234_567 * 10_000).to_le_bytes());
        let page = parse_reply(&reply(REQUEST_FLAGS, 1, 8, 0, vec![(0, row)]), &request()).unwrap();
        assert_eq!(page.items[0].path, "D:\\资料\\😀.txt");
        assert_eq!(page.items[0].size, Some(0));
        assert_eq!(page.items[0].modified, Some(1_234_567));
        assert_eq!((page.total, page.offset, page.sort_applied), (8, 0, true));
    }

    #[test]
    fn absent_and_unknown_metadata_are_null_and_sort_fallback_is_reported() {
        let mut request = request();
        request.sort = "modified".into();
        let page = parse_reply(
            &reply(4, 1, 1, 0, vec![(0, string("C:\\file.txt"))]),
            &request,
        )
        .unwrap();
        assert_eq!((page.items[0].size, page.items[0].modified), (None, None));
        assert!(!page.sort_applied);
        let mut row = string("C:\\file.txt");
        row.extend_from_slice(&u64::MAX.to_le_bytes());
        row.extend_from_slice(&0u64.to_le_bytes());
        let page = parse_reply(&reply(REQUEST_FLAGS, 14, 1, 0, vec![(0, row)]), &request).unwrap();
        assert_eq!((page.items[0].size, page.items[0].modified), (None, None));
        assert!(page.sort_applied);
        assert_eq!(filetime_ms(u64::MAX), None);
    }

    #[test]
    fn extension_precedes_size_in_actual_request_data_order() {
        let mut row = string("C:\\test.txt");
        row.extend(string("txt"));
        row.extend_from_slice(&13u64.to_le_bytes());
        let page = parse_reply(&reply(4 | 8 | 16, 1, 1, 0, vec![(0, row)]), &request()).unwrap();
        assert_eq!(page.items[0].size, Some(13));
    }

    #[test]
    fn malformed_headers_offsets_lengths_terminators_and_overlap_are_rejected() {
        assert!(parse_reply(&[0; 19], &request()).is_err());
        let valid = reply(4, 1, 1, 0, vec![(0, string("C:\\file.txt"))]);
        let mut invalid_offset = valid.clone();
        invalid_offset[24..28].copy_from_slice(&0u32.to_le_bytes());
        assert!(parse_reply(&invalid_offset, &request()).is_err());
        let mut invalid_length = valid.clone();
        invalid_length[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_reply(&invalid_length, &request()).is_err());
        let mut invalid_terminator = valid.clone();
        let last = invalid_terminator.len() - 1;
        invalid_terminator[last] = 1;
        assert!(parse_reply(&invalid_terminator, &request()).is_err());
        let mut overlap = reply(4, 1, 2, 0, vec![(0, string("C:\\a")), (0, string("C:\\b"))]);
        overlap[32..36].copy_from_slice(&36u32.to_le_bytes());
        assert!(parse_reply(&overlap, &request()).is_err());
        let mut too_many = request();
        too_many.limit = 0;
        assert!(parse_reply(&valid, &too_many).is_err());
        assert!(parse_reply(&reply(4, 1, 1, 1, vec![(0, string("C:\\a"))]), &request()).is_err());
        assert!(parse_reply(
            &reply(4 | 128, 1, 1, 0, vec![(0, string("C:\\a"))]),
            &request()
        )
        .is_err());
    }

    #[test]
    fn category_mismatch_is_rejected_and_empty_out_of_range_page_is_valid() {
        assert!(parse_reply(
            &reply(4, 1, 1, 0, vec![(1, string("C:\\Folder"))]),
            &request()
        )
        .is_err());
        let mut request = request();
        request.category = "folder".into();
        request.offset = 3;
        let page = parse_reply(
            &reply(4, 1, 5, 3, vec![(1, string("C:\\Folder"))]),
            &request,
        )
        .unwrap();
        assert_eq!(page.items[0].kind, "folder");
        request.offset = 100;
        let empty = parse_reply(&reply(4, 1, 5, 100, vec![]), &request).unwrap();
        assert!(empty.items.is_empty());
        request.offset = 0;
        let drive = parse_reply(&reply(4, 1, 1, 0, vec![(2, string("C:"))]), &request).unwrap();
        assert_eq!(drive.items[0].path, "C:\\");
    }

    #[test]
    fn query_layout_and_literals_cannot_escape_the_category_filter() {
        let mut request = request();
        request.query = "content:secret | folder: \"😀\\.*".into();
        request.offset = 7;
        request.limit = 9;
        request.sort = "size".into();
        let bytes = query_bytes(&request, 0x11223344, 73).unwrap();
        let header: Vec<u32> = bytes[..28]
            .chunks_exact(4)
            .map(|part| u32::from_le_bytes(part.try_into().unwrap()))
            .collect();
        assert_eq!(header, [0x11223344, 73, 4, 7, 9, REQUEST_FLAGS, 6]);
        let encoded: Vec<u16> = bytes[28..bytes.len() - 2]
            .chunks_exact(2)
            .map(|part| u16::from_le_bytes([part[0], part[1]]))
            .collect();
        let query = String::from_utf16(&encoded).unwrap();
        assert!(query.starts_with("file: path:regex:\""));
        assert!(query.ends_with('"'));
        assert!(!query.contains("content:"));
        assert!(!query.contains("folder:"));
        assert!(!query.contains('|'));
        assert_eq!(query.matches('"').count(), 2);
        assert!(query.contains("\\x{1f600}"));
        assert_eq!(&bytes[bytes.len() - 2..], &[0, 0]);
        request.category = "folder".into();
        assert!(literal_query(&request)
            .unwrap()
            .starts_with("folder: path:regex:"));
        request.query.clear();
        assert!(literal_query(&request).is_err());
    }
}
fn invalid() -> String {
    "Everything 返回了无效的 IPC 结果".into()
}
