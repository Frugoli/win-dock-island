//! Windows Jump Lists, as shown by the Windows 11 taskbar.
//!
//! * **Custom destinations** (`%APPDATA%\Microsoft\Windows\Recent\CustomDestinations\*.customDestinations-ms`)
//!   hold app-defined categories ("Mais visitados", ...) and **Tasks** ("Nova janela InPrivate").
//!   They are parsed here in pure Rust (format + embedded MS-SHLLINK shell links) so the logic
//!   is unit-tested on any host.
//! * **Recent / Frequent** items come from `IApplicationDocumentLists` (Windows only, `win11.rs`).
//!
//! Custom destination files are named after a hash of the AppID; rather than reproducing that
//! hash, each file is matched to an app by the executable its shell links point to.

use dock_core::{normalize_exe_filename, JumpList, JumpListCategory, JumpListEntry};
use std::path::{Path, PathBuf};

const CATEGORY_FOOTER: u32 = 0xBABF_FBAB;
/// `CLSID_ShellLink` = `{00021401-0000-0000-C000-000000000046}` in on-disk byte order.
pub const CLSID_SHELL_LINK_BYTES: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];
/// `FMTID_SummaryInformation`-style key of `PKEY_Title` `{F29F85E0-4FF9-1068-AB91-08002B27B3D9}`.
const FMTID_TITLE: [u8; 16] = guid_bytes(0xF29F85E0, 0x4FF9, 0x1068, [0xAB, 0x91, 0x08, 0x00, 0x2B, 0x27, 0xB3, 0xD9]);
const PID_TITLE: u32 = 2;
/// `PKEY_AppUserModel_*` format id `{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}`.
const FMTID_APP_USER_MODEL: [u8; 16] =
    guid_bytes(0x9F4C2855, 0x9F79, 0x4B39, [0xA8, 0xD0, 0xE1, 0xD4, 0x2D, 0xE1, 0xD5, 0xF3]);
const PID_IS_DEST_LIST_SEPARATOR: u32 = 6;
/// String-named property sets (`{D5CDD505-2E9C-101B-9397-08002B2CF9AE}`) use a different layout.
const FMTID_STRING_NAMED: [u8; 16] =
    guid_bytes(0xD5CDD505, 0x2E9C, 0x101B, [0x93, 0x97, 0x08, 0x00, 0x2B, 0x2C, 0xF9, 0xAE]);

const VT_BOOL: u16 = 0x000B;
const VT_LPWSTR: u16 = 0x001F;

pub const fn guid_bytes(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> [u8; 16] {
    let a = d1.to_le_bytes();
    let b = d2.to_le_bytes();
    let c = d3.to_le_bytes();
    [
        a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7],
    ]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JumpListParseError {
    Truncated(&'static str),
    BadHeader,
    UnsupportedEntryClass([u8; 16]),
}

/// Fields of one serialized shell link (MS-SHLLINK) relevant to a Jump List entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellLinkData {
    /// Byte range of the link inside the parsed buffer (to re-load it through COM on Windows).
    pub span: (usize, usize),
    /// `PKEY_Title` from the embedded property store (Jump List display name).
    pub title: Option<String>,
    /// `NAME_STRING` (link description), used when there is no title.
    pub description: Option<String>,
    pub arguments: String,
    /// Target from `LinkInfo` (local base path) or the environment-variable block.
    pub target: Option<String>,
    pub icon_location: Option<String>,
    pub is_separator: bool,
}

impl ShellLinkData {
    pub fn display_title(&self) -> Option<String> {
        self.title
            .clone()
            .or_else(|| self.description.clone())
            .filter(|t| !t.trim().is_empty())
    }
}

/// Windows "known" Jump List categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnownCategory {
    Frequent,
    Recent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawCategory {
    Custom { title: String, links: Vec<ShellLinkData> },
    Known(KnownCategory),
    Tasks(Vec<ShellLinkData>),
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8], pos: usize) -> Self {
        Self { buf, pos }
    }
    fn take(&mut self, n: usize, what: &'static str) -> Result<&'a [u8], JumpListParseError> {
        let end = self.pos.checked_add(n).ok_or(JumpListParseError::Truncated(what))?;
        let slice = self.buf.get(self.pos..end).ok_or(JumpListParseError::Truncated(what))?;
        self.pos = end;
        Ok(slice)
    }
    fn u16(&mut self, what: &'static str) -> Result<u16, JumpListParseError> {
        let b = self.take(2, what)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self, what: &'static str) -> Result<u32, JumpListParseError> {
        let b = self.take(4, what)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn peek_u32(&self) -> Option<u32> {
        self.buf
            .get(self.pos..self.pos + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

fn utf16_lossy(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

fn ansi_cstr(buf: &[u8], offset: usize) -> Option<String> {
    let rest = buf.get(offset..)?;
    let end = rest.iter().position(|&b| b == 0)?;
    // Code-page conversion is unavailable here; ASCII covers the vast majority of paths.
    Some(rest[..end].iter().map(|&b| b as char).collect())
}

fn utf16_cstr(buf: &[u8], offset: usize) -> Option<String> {
    let rest = buf.get(offset..)?;
    let mut units = Vec::new();
    for c in rest.chunks_exact(2) {
        let u = u16::from_le_bytes([c[0], c[1]]);
        if u == 0 {
            return Some(String::from_utf16_lossy(&units));
        }
        units.push(u);
    }
    None
}

/// Parses the `LinkInfo` structure and returns the local target path, if any.
fn parse_link_info(info: &[u8]) -> Option<String> {
    let rd = |o: usize| info.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let header_size = rd(4)?;
    let flags = rd(8)?;
    if flags & 1 == 0 {
        return None; // No VolumeIDAndLocalBasePath
    }
    let suffix_offset = rd(24)?;
    if header_size >= 0x24 {
        let base_u = rd(28)?;
        let suffix_u = rd(32).unwrap_or(0);
        if base_u > 0
            && let Some(base) = utf16_cstr(info, base_u)
        {
            let suffix = if suffix_u > 0 { utf16_cstr(info, suffix_u).unwrap_or_default() } else { String::new() };
            return Some(base + &suffix);
        }
    }
    let base = ansi_cstr(info, rd(16)?)?;
    let suffix = if suffix_offset > 0 { ansi_cstr(info, suffix_offset).unwrap_or_default() } else { String::new() };
    Some(base + &suffix)
}

/// Reads string/bool values from a serialized property store (MS-PROPSTORE).
fn parse_property_store(data: &[u8], link: &mut ShellLinkData) {
    let mut pos = 0usize;
    while pos + 4 <= data.len() {
        let storage_size = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
        if storage_size == 0 || pos + storage_size > data.len() || storage_size < 24 {
            break;
        }
        let storage = &data[pos..pos + storage_size];
        let fmtid: [u8; 16] = storage[8..24].try_into().unwrap_or([0; 16]);
        if fmtid != FMTID_STRING_NAMED {
            let mut vp = 24usize;
            while vp + 4 <= storage.len() {
                let value_size =
                    u32::from_le_bytes([storage[vp], storage[vp + 1], storage[vp + 2], storage[vp + 3]]) as usize;
                if value_size == 0 || vp + value_size > storage.len() || value_size < 13 {
                    break;
                }
                let value = &storage[vp..vp + value_size];
                let id = u32::from_le_bytes([value[4], value[5], value[6], value[7]]);
                let vt = u16::from_le_bytes([value[9], value[10]]);
                let payload = &value[13..];
                match (fmtid, id, vt) {
                    (FMTID_TITLE, PID_TITLE, VT_LPWSTR) if payload.len() >= 4 => {
                        let chars = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
                        let end = (4 + chars * 2).min(payload.len());
                        let s = utf16_lossy(&payload[4..end]);
                        if !s.is_empty() {
                            link.title = Some(s);
                        }
                    }
                    (FMTID_APP_USER_MODEL, PID_IS_DEST_LIST_SEPARATOR, VT_BOOL) if payload.len() >= 2 => {
                        link.is_separator = i16::from_le_bytes([payload[0], payload[1]]) != 0;
                    }
                    _ => {}
                }
                vp += value_size;
            }
        }
        pos += storage_size;
    }
}

/// Parses one MS-SHLLINK shell link starting at `start`. Returns the data and the end offset.
pub fn parse_shell_link(buf: &[u8], start: usize) -> Result<(ShellLinkData, usize), JumpListParseError> {
    let mut r = Reader::new(buf, start);
    let header_size = r.u32("link header")?;
    if header_size != 0x4C {
        return Err(JumpListParseError::BadHeader);
    }
    let clsid = r.take(16, "link clsid")?;
    if clsid != CLSID_SHELL_LINK_BYTES {
        return Err(JumpListParseError::BadHeader);
    }
    let flags = r.u32("link flags")?;
    r.take(76 - 24, "link header body")?;

    let mut link = ShellLinkData::default();
    if flags & (1 << 0) != 0 {
        let size = r.u16("idlist size")? as usize;
        r.take(size, "idlist")?;
    }
    if flags & (1 << 1) != 0 {
        let info_start = r.pos;
        let size = r.u32("linkinfo size")? as usize;
        if size < 4 {
            return Err(JumpListParseError::Truncated("linkinfo"));
        }
        r.pos = info_start;
        let info = r.take(size, "linkinfo")?;
        link.target = parse_link_info(info);
    }
    let unicode = flags & (1 << 7) != 0;
    let read_string = |r: &mut Reader<'_>| -> Result<String, JumpListParseError> {
        let count = r.u16("string count")? as usize;
        let bytes = r.take(if unicode { count * 2 } else { count }, "string data")?;
        Ok(if unicode {
            utf16_lossy(bytes)
        } else {
            bytes.iter().map(|&b| b as char).collect()
        })
    };
    if flags & (1 << 2) != 0 {
        link.description = Some(read_string(&mut r)?).filter(|s| !s.is_empty());
    }
    if flags & (1 << 3) != 0 {
        let _relative = read_string(&mut r)?;
    }
    if flags & (1 << 4) != 0 {
        let _working_dir = read_string(&mut r)?;
    }
    if flags & (1 << 5) != 0 {
        link.arguments = read_string(&mut r)?;
    }
    if flags & (1 << 6) != 0 {
        link.icon_location = Some(read_string(&mut r)?).filter(|s| !s.is_empty());
    }

    // ExtraData blocks until the terminal block (size < 4).
    loop {
        let size = r.u32("extra block size")? as usize;
        if size < 4 {
            break;
        }
        let body = r.take(size - 4, "extra block")?;
        if body.len() < 4 {
            continue;
        }
        let signature = u32::from_le_bytes([body[0], body[1], body[2], body[3]]);
        let data = &body[4..];
        match signature {
            0xA000_0001 if link.target.is_none() && data.len() >= 260 + 520 => {
                let unicode_target = utf16_lossy(&data[260..260 + 520]);
                let target = if unicode_target.is_empty() {
                    ansi_cstr(&data[..260], 0).unwrap_or_default()
                } else {
                    unicode_target
                };
                if !target.is_empty() {
                    link.target = Some(target);
                }
            }
            0xA000_0009 => parse_property_store(data, &mut link),
            _ => {}
        }
    }
    link.span = (start, r.pos);
    Ok((link, r.pos))
}

fn parse_entries(r: &mut Reader<'_>, count: u32) -> Result<Vec<ShellLinkData>, JumpListParseError> {
    let mut out = Vec::with_capacity(count.min(64) as usize);
    for _ in 0..count {
        let clsid: [u8; 16] = r.take(16, "entry clsid")?.try_into().unwrap_or([0; 16]);
        if clsid != CLSID_SHELL_LINK_BYTES {
            // Entry lengths are only known for shell links; stop rather than misparse.
            return Err(JumpListParseError::UnsupportedEntryClass(clsid));
        }
        let (link, end) = parse_shell_link(r.buf, r.pos)?;
        r.pos = end;
        out.push(link);
    }
    Ok(out)
}

/// Parses a `.customDestinations-ms` file. Categories parsed before an unsupported entry are
/// still returned (partial results beat an empty Jump List).
pub fn parse_custom_destinations(buf: &[u8]) -> Result<Vec<RawCategory>, JumpListParseError> {
    let mut r = Reader::new(buf, 0);
    let _version = r.u32("file version")?;
    let category_count = r.u32("category count")?;
    let _reserved = r.u32("reserved")?;
    let mut categories = Vec::new();
    for _ in 0..category_count.min(64) {
        let kind = match r.u32("category type") {
            Ok(k) => k,
            Err(e) if categories.is_empty() => return Err(e),
            Err(_) => break,
        };
        let parsed = match kind {
            0 => (|| {
                let chars = r.u16("category title")? as usize;
                let title = utf16_lossy(r.take(chars * 2, "category title")?);
                let count = r.u32("category entries")?;
                Ok(RawCategory::Custom { title, links: parse_entries(&mut r, count)? })
            })(),
            1 => r.u32("known category").map(|id| {
                RawCategory::Known(if id == 1 { KnownCategory::Frequent } else { KnownCategory::Recent })
            }),
            2 => (|| {
                let count = r.u32("task entries")?;
                Ok(RawCategory::Tasks(parse_entries(&mut r, count)?))
            })(),
            _ => Err(JumpListParseError::BadHeader),
        };
        match parsed {
            Ok(cat) => categories.push(cat),
            Err(e) if categories.is_empty() => return Err(e),
            Err(_) => break,
        }
        if r.peek_u32() == Some(CATEGORY_FOOTER) {
            r.pos += 4;
        }
    }
    Ok(categories)
}

/// Executable filenames the links of a parsed file point at (for matching files to apps).
pub fn link_targets(categories: &[RawCategory]) -> impl Iterator<Item = &str> {
    categories
        .iter()
        .flat_map(|c| match c {
            RawCategory::Custom { links, .. } | RawCategory::Tasks(links) => links.as_slice(),
            RawCategory::Known(_) => &[],
        })
        .filter_map(|l| l.target.as_deref())
}

/// How many links of `categories` launch `exe_path` (compared by normalized file name).
pub fn match_score(categories: &[RawCategory], exe_path: &str) -> usize {
    let want = normalize_exe_filename(exe_path);
    if want.is_empty() {
        return 0;
    }
    link_targets(categories)
        .filter(|t| normalize_exe_filename(t) == want)
        .count()
}

/// Known folder substitutions used by Windows for implicit (exe-path based) AppIDs.
pub const IMPLICIT_APPID_FOLDERS: &[(&str, &str)] = &[
    ("%SystemRoot%\\System32", "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}"),
    ("%SystemRoot%\\SysWOW64", "{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}"),
    ("%SystemRoot%", "{F38BF404-1D43-42F2-9305-67DE0B28FC23}"),
    ("%ProgramFiles%", "{6D809377-6AF0-444B-8957-A3773F02200E}"),
    ("%ProgramFiles(x86)%", "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}"),
    ("%LOCALAPPDATA%", "{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}"),
    ("%APPDATA%", "{3EB685DB-65F9-4CF6-A03A-E3EF65729F3D}"),
    ("%USERPROFILE%", "{5E6C858F-0E22-4760-9AFE-EA3317B67173}"),
];

/// Computes the implicit AppID Windows assigns to a desktop app without an explicit
/// AppUserModelID: its executable path with the longest known-folder prefix replaced by the
/// folder GUID (e.g. `{1AC14E77-...}\notepad.exe`). `folders` maps resolved folder paths to GUIDs.
pub fn implicit_app_id(exe_path: &str, folders: &[(String, &str)]) -> Option<String> {
    let path = exe_path.trim().replace('/', "\\");
    if path.is_empty() {
        return None;
    }
    let lower = path.to_ascii_lowercase();
    folders
        .iter()
        .filter(|(prefix, _)| !prefix.is_empty())
        .filter_map(|(prefix, guid)| {
            let p = prefix.trim_end_matches('\\').to_ascii_lowercase();
            let rest = lower.strip_prefix(&p)?;
            rest.starts_with('\\').then_some((p.len(), *guid))
        })
        .max_by_key(|(len, _)| *len)
        .map(|(len, guid)| format!("{guid}{}", &path[len..]))
}

/// Resolves [`IMPLICIT_APPID_FOLDERS`] against the environment.
pub fn resolve_known_folders() -> Vec<(String, &'static str)> {
    IMPLICIT_APPID_FOLDERS
        .iter()
        .filter_map(|(raw, guid)| {
            let var_end = raw[1..].find('%')? + 1;
            let var = &raw[1..var_end];
            let value = std::env::var(var)
                .ok()
                .or_else(|| (var == "SystemRoot").then(|| std::env::var("windir").ok()).flatten())?;
            Some((format!("{value}{}", &raw[var_end + 1..]), *guid))
        })
        .collect()
}

pub fn custom_destinations_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|appdata| {
        PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Recent")
            .join("CustomDestinations")
    })
}

/// Finds and parses the custom destinations file best matching `exe_path`.
/// Returns the categories and the raw file bytes (for COM re-loading of each link on Windows).
pub fn find_custom_destinations(dir: &Path, exe_path: &str) -> Option<(Vec<RawCategory>, Vec<u8>)> {
    let mut best: Option<(usize, Vec<RawCategory>, Vec<u8>)> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        let is_custom = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("customDestinations-ms"));
        if !is_custom || entry.metadata().map(|m| m.len() > 4 * 1024 * 1024).unwrap_or(true) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(categories) = parse_custom_destinations(&bytes) else {
            continue;
        };
        let score = match_score(&categories, exe_path);
        if score > 0 && best.as_ref().is_none_or(|(s, _, _)| score > *s) {
            best = Some((score, categories, bytes));
        }
    }
    best.map(|(_, c, b)| (c, b))
}

/// Builds the Jump List from parsed custom categories.
/// * `resolve_link` turns a link into an entry (Windows uses COM to resolve IDList-only targets).
/// * `known` supplies Recent/Frequent items for known categories.
/// * `resolve_string` expands `@resource` indirect strings.
pub fn assemble_jump_list(
    categories: Option<&[RawCategory]>,
    mut resolve_link: impl FnMut(&ShellLinkData) -> Option<JumpListEntry>,
    mut known: impl FnMut(KnownCategory) -> Vec<JumpListEntry>,
    mut resolve_string: impl FnMut(&str) -> String,
) -> JumpList {
    let mut list = JumpList::default();
    let Some(categories) = categories else {
        // Apps without a custom list show "Recente" (Windows default Jump List).
        let entries = known(KnownCategory::Recent);
        if !entries.is_empty() {
            list.categories.push(JumpListCategory { title: "Recente".into(), entries });
        }
        return list;
    };
    let mut links_to_entries = |links: &[ShellLinkData], resolve_string: &mut dyn FnMut(&str) -> String| {
        links
            .iter()
            .filter(|l| !l.is_separator)
            .filter_map(|l| {
                let mut e = resolve_link(l)?;
                e.title = resolve_string(&e.title);
                (!e.title.trim().is_empty()).then_some(e)
            })
            .collect::<Vec<_>>()
    };
    for category in categories {
        match category {
            RawCategory::Custom { title, links } => {
                let entries = links_to_entries(links, &mut resolve_string);
                if !entries.is_empty() {
                    list.categories.push(JumpListCategory { title: resolve_string(title), entries });
                }
            }
            RawCategory::Known(kind) => {
                let entries = known(*kind);
                if !entries.is_empty() {
                    let title = match kind {
                        KnownCategory::Frequent => "Frequente",
                        KnownCategory::Recent => "Recente",
                    };
                    list.categories.push(JumpListCategory { title: title.into(), entries });
                }
            }
            RawCategory::Tasks(links) => {
                list.tasks.extend(links_to_entries(links, &mut resolve_string));
            }
        }
    }
    list
}

/// Pure fallback for turning a link into an entry when COM is unavailable.
pub fn link_to_entry(link: &ShellLinkData) -> Option<JumpListEntry> {
    let target = link.target.clone()?;
    let title = link.display_title().unwrap_or_else(|| {
        Path::new(&target)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default()
    });
    Some(JumpListEntry {
        title,
        target,
        args: link.arguments.clone(),
        is_folder: false,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
    }

    fn property_store(title: Option<&str>, separator: bool) -> Vec<u8> {
        let mut values = Vec::new();
        let mut storages = Vec::new();
        if let Some(t) = title {
            let mut v = Vec::new();
            let chars = t.encode_utf16().count() as u32 + 1;
            v.extend_from_slice(&PID_TITLE.to_le_bytes());
            v.push(0);
            v.extend_from_slice(&VT_LPWSTR.to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes());
            v.extend_from_slice(&chars.to_le_bytes());
            v.extend_from_slice(&utf16(t));
            v.extend_from_slice(&[0, 0]);
            while (v.len() + 4) % 4 != 0 {
                v.push(0);
            }
            values.push((FMTID_TITLE, v));
        }
        if separator {
            let mut v = Vec::new();
            v.extend_from_slice(&PID_IS_DEST_LIST_SEPARATOR.to_le_bytes());
            v.push(0);
            v.extend_from_slice(&VT_BOOL.to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes());
            v.extend_from_slice(&(-1i16).to_le_bytes());
            v.extend_from_slice(&[0, 0, 0]);
            values.push((FMTID_APP_USER_MODEL, v));
        }
        for (fmtid, v) in values {
            let mut storage = Vec::new();
            let mut value = Vec::new();
            value.extend_from_slice(&((v.len() + 4) as u32).to_le_bytes());
            value.extend_from_slice(&v);
            storage.extend_from_slice(&((24 + value.len() + 4) as u32).to_le_bytes());
            storage.extend_from_slice(b"1SPS");
            storage.extend_from_slice(&fmtid);
            storage.extend_from_slice(&value);
            storage.extend_from_slice(&0u32.to_le_bytes());
            storages.extend_from_slice(&storage);
        }
        storages.extend_from_slice(&0u32.to_le_bytes());
        storages
    }

    /// Builds a minimal but spec-conformant MS-SHLLINK blob.
    pub(crate) fn shell_link(target: Option<&str>, args: &str, title: Option<&str>, separator: bool) -> Vec<u8> {
        let mut flags = 1u32 << 7; // IsUnicode
        if target.is_some() {
            flags |= 1 << 1;
        }
        if !args.is_empty() {
            flags |= 1 << 5;
        }
        flags |= 1; // tiny IDList to exercise skipping
        let mut out = Vec::new();
        out.extend_from_slice(&0x4Cu32.to_le_bytes());
        out.extend_from_slice(&CLSID_SHELL_LINK_BYTES);
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&[0u8; 76 - 24]);
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&[2, 0, 0, 0]);
        if let Some(t) = target {
            let path = t.as_bytes();
            let header = 0x1Cu32;
            let base_off = header;
            let suffix_off = base_off + path.len() as u32 + 1;
            let size = suffix_off + 1;
            let mut info = Vec::new();
            info.extend_from_slice(&size.to_le_bytes());
            info.extend_from_slice(&header.to_le_bytes());
            info.extend_from_slice(&1u32.to_le_bytes());
            info.extend_from_slice(&0u32.to_le_bytes()); // volume id offset (unused here)
            info.extend_from_slice(&base_off.to_le_bytes());
            info.extend_from_slice(&0u32.to_le_bytes());
            info.extend_from_slice(&suffix_off.to_le_bytes());
            info.extend_from_slice(path);
            info.push(0);
            info.push(0);
            out.extend_from_slice(&info);
        }
        if !args.is_empty() {
            out.extend_from_slice(&(args.encode_utf16().count() as u16).to_le_bytes());
            out.extend_from_slice(&utf16(args));
        }
        let store = property_store(title, separator);
        out.extend_from_slice(&((store.len() + 8) as u32).to_le_bytes());
        out.extend_from_slice(&0xA000_0009u32.to_le_bytes());
        out.extend_from_slice(&store);
        out.extend_from_slice(&0u32.to_le_bytes()); // terminal block
        out
    }

    pub(crate) fn custom_destinations_file() -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(&2u32.to_le_bytes());
        f.extend_from_slice(&3u32.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        // Custom category "Mais visitados" with one link
        f.extend_from_slice(&0u32.to_le_bytes());
        let title = "Mais visitados";
        f.extend_from_slice(&(title.encode_utf16().count() as u16).to_le_bytes());
        f.extend_from_slice(&utf16(title));
        f.extend_from_slice(&1u32.to_le_bytes());
        f.extend_from_slice(&CLSID_SHELL_LINK_BYTES);
        f.extend_from_slice(&shell_link(Some(r"C:\Program Files\Edge\msedge.exe"), "https://github.com", Some("GitHub"), false));
        f.extend_from_slice(&CATEGORY_FOOTER.to_le_bytes());
        // Known category: Recent
        f.extend_from_slice(&1u32.to_le_bytes());
        f.extend_from_slice(&2u32.to_le_bytes());
        f.extend_from_slice(&CATEGORY_FOOTER.to_le_bytes());
        // Tasks: two links and a separator
        f.extend_from_slice(&2u32.to_le_bytes());
        f.extend_from_slice(&3u32.to_le_bytes());
        for (args, title, sep) in [
            ("--new-window", Some("Nova janela"), false),
            ("", None, true),
            ("--inprivate", Some("Nova janela InPrivate"), false),
        ] {
            f.extend_from_slice(&CLSID_SHELL_LINK_BYTES);
            f.extend_from_slice(&shell_link(Some(r"C:\Program Files\Edge\msedge.exe"), args, title, sep));
        }
        f.extend_from_slice(&CATEGORY_FOOTER.to_le_bytes());
        f
    }

    #[test]
    fn parses_shell_link_target_args_title_and_separator() {
        let blob = shell_link(Some(r"C:\Tools\app.exe"), "--flag \"a b\"", Some("Minha tarefa"), false);
        let (link, end) = parse_shell_link(&blob, 0).unwrap();
        assert_eq!(end, blob.len());
        assert_eq!(link.target.as_deref(), Some(r"C:\Tools\app.exe"));
        assert_eq!(link.arguments, "--flag \"a b\"");
        assert_eq!(link.title.as_deref(), Some("Minha tarefa"));
        assert!(!link.is_separator);

        let sep = shell_link(None, "", None, true);
        let (link, _) = parse_shell_link(&sep, 0).unwrap();
        assert!(link.is_separator && link.target.is_none());

        // Truncated input is an error, never a panic
        for cut in [0, 10, 80, blob.len() - 3] {
            assert!(parse_shell_link(&blob[..cut], 0).is_err());
        }
    }

    #[test]
    fn parses_custom_destinations_and_assembles_windows11_jump_list() {
        let file = custom_destinations_file();
        let cats = parse_custom_destinations(&file).unwrap();
        assert_eq!(cats.len(), 3);
        assert!(matches!(&cats[0], RawCategory::Custom { title, links } if title == "Mais visitados" && links.len() == 1));
        assert_eq!(cats[1], RawCategory::Known(KnownCategory::Recent));
        assert!(matches!(&cats[2], RawCategory::Tasks(links) if links.len() == 3));
        assert_eq!(match_score(&cats, r"C:\Program Files\Edge\MSEDGE.EXE"), 4);
        assert_eq!(match_score(&cats, r"C:\Windows\notepad.exe"), 0);

        let recent = vec![JumpListEntry {
            title: "relatorio.pdf".into(),
            target: r"C:\Docs\relatorio.pdf".into(),
            args: String::new(),
            is_folder: false,
        }];
        let list = assemble_jump_list(
            Some(&cats),
            link_to_entry,
            |k| if k == KnownCategory::Recent { recent.clone() } else { vec![] },
            |s| s.to_string(),
        );
        let titles: Vec<_> = list.categories.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, vec!["Mais visitados", "Recente"]);
        assert_eq!(list.categories[0].entries[0].args, "https://github.com");
        let tasks: Vec<_> = list.tasks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(tasks, vec!["Nova janela", "Nova janela InPrivate"]);

        // No custom file: Windows shows the default "Recente" category only
        let default = assemble_jump_list(None, link_to_entry, |_| recent.clone(), |s| s.to_string());
        assert_eq!(default.categories.len(), 1);
        assert!(default.tasks.is_empty());

        // Corrupted tail keeps the categories parsed before it
        let partial = parse_custom_destinations(&file[..file.len() - 40]).unwrap();
        assert_eq!(partial.len(), 2);
        assert!(parse_custom_destinations(&[1, 2, 3]).is_err());
    }

    #[test]
    fn finds_matching_custom_destinations_file_on_disk() {
        let dir = std::env::temp_dir().join(format!("dock_jl_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("aaaa.customDestinations-ms"), custom_destinations_file()).unwrap();
        std::fs::write(dir.join("bbbb.customDestinations-ms"), b"garbage").unwrap();
        std::fs::write(dir.join("ignored.txt"), b"x").unwrap();
        let (cats, bytes) = find_custom_destinations(&dir, r"D:\Other\msedge.exe").expect("match by exe name");
        assert_eq!(cats.len(), 3);
        assert!(!bytes.is_empty());
        assert!(find_custom_destinations(&dir, "code.exe").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn implicit_app_ids_substitute_the_longest_known_folder() {
        let folders = vec![
            (r"C:\Windows".to_string(), "{F38BF404-1D43-42F2-9305-67DE0B28FC23}"),
            (r"C:\Windows\System32".to_string(), "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}"),
            (r"C:\Program Files".to_string(), "{6D809377-6AF0-444B-8957-A3773F02200E}"),
        ];
        assert_eq!(
            implicit_app_id(r"c:\windows\system32\notepad.exe", &folders).as_deref(),
            Some(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe")
        );
        assert_eq!(
            implicit_app_id(r"C:\Program Files\Microsoft VS Code\Code.exe", &folders).as_deref(),
            Some(r"{6D809377-6AF0-444B-8957-A3773F02200E}\Microsoft VS Code\Code.exe")
        );
        // "C:\Program Files (x86)" must not match the "C:\Program Files" prefix
        assert_eq!(implicit_app_id(r"C:\Program Files (x86)\x.exe", &folders), None);
        assert_eq!(implicit_app_id("", &folders), None);
    }
}
