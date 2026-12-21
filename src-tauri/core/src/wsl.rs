//! Pure helpers (formerly in the Electron host): path conversion, wsl.exe output decoding,
//! the bash launcher script and the wsl.exe argument list.

use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// Converts a Windows path (`C:\...`, `\\wsl.localhost\Distro\...`, `\\wsl$\...`, with or without
/// the `\\?\` / `\\?\UNC\` prefixes) into the matching Linux path inside WSL2.
/// A path that is already a Linux path (starts with `/`) is returned unchanged.
pub fn to_wsl_path(win_path: &str) -> String {
    if win_path.starts_with('/') {
        return win_path.to_string();
    }
    let mut p = win_path;
    if let Some(rest) = p.strip_prefix(r"\\?\UNC\") {
        // \\?\UNC\server\share -> \\server\share
        return to_wsl_path(&format!(r"\\{rest}"));
    }
    if let Some(rest) = p.strip_prefix(r"\\?\") {
        p = rest;
    }

    let lower = p.to_ascii_lowercase();
    for prefix in [r"\\wsl.localhost\", r"\\wsl$\"] {
        if lower.starts_with(prefix) {
            let after = &p[prefix.len()..];
            // skip the distro name
            if let Some(idx) = after.find('\\') {
                return format!("/{}", after[idx + 1..].replace('\\', "/"));
            }
        }
    }

    let bytes = p.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        return format!("/mnt/{drive}/{}", p[3..].replace('\\', "/"));
    }

    p.replace('\\', "/")
}

/// wsl.exe writes UTF-16LE for `--list` and UTF-8 elsewhere.
pub fn decode_wsl_output(buf: &[u8]) -> String {
    let looks_utf16 = buf.len() >= 2 && (buf[1] == 0 || (buf[0] == 0xff && buf[1] == 0xfe));
    let text = if looks_utf16 {
        let units: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(buf).into_owned()
    };
    text.trim_start_matches('\u{feff}').replace('\0', "")
}

/// Same rule as `TIME_ZONE_RE` (`^[A-Za-z_]+(\/[A-Za-z0-9_+\-]+)*$`).
pub fn is_valid_time_zone(tz: &str) -> bool {
    let mut parts = tz.split('/');
    let first = parts.next().unwrap_or("");
    if first.is_empty() || !first.chars().all(|c| c.is_ascii_alphabetic() || c == '_') {
        return false;
    }
    parts.all(|p| {
        !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '+' || c == '-')
    })
}

pub fn validated_time_zone() -> Option<String> {
    iana_time_zone::get_timezone().ok().filter(|tz| is_valid_time_zone(tz))
}

/// The script handed to `bash -lc`. Lines are joined with `\n` (never `; `, which yields `then;`).
pub fn build_bash_cmd(script_wsl_path: &str, poll_ms: u64, tz: Option<&str>) -> String {
    let tz_prefix = tz.map(|t| format!("TZ={t} ")).unwrap_or_default();
    let escaped = script_wsl_path.replace('"', "\\\"");
    [
        r#"export PATH="$HOME/.local/bin:$PATH""#.to_string(),
        "if ! command -v node >/dev/null 2>&1; then".to_string(),
        r#"  NVM_DIR="${NVM_DIR:-$HOME/.nvm}""#.to_string(),
        r#"  LATEST_NODE="$(ls -1 "$NVM_DIR/versions/node" 2>/dev/null | sort -V | tail -n 1)""#.to_string(),
        r#"  [ -n "$LATEST_NODE" ] && export PATH="$NVM_DIR/versions/node/$LATEST_NODE/bin:$PATH""#.to_string(),
        "fi".to_string(),
        format!(r#"{tz_prefix}ISLAND_POLL_MS={poll_ms} exec node "{escaped}""#),
    ]
    .join("\n")
}

/// `[-d <distro>] -e bash -lc <cmd>`: with `-e` the command skips the default WSL shell,
/// which would otherwise expand `$NVM_DIR`, `$(ls ...)` before the inner bash sees them.
pub fn wsl_args(distro: &str, bash_cmd: &str) -> Vec<String> {
    let mut args = Vec::new();
    let d = distro.trim();
    if !d.is_empty() {
        args.push("-d".into());
        args.push(d.into());
    }
    args.extend(["-e".into(), "bash".into(), "-lc".into(), bash_cmd.to_string()]);
    args
}

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn hidden_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Runs `wsl.exe <args>` with an 8s timeout. `None` = could not run it (spawn error / timeout).
/// A non-zero exit is normal (e.g. "no running distributions") and still returns the output.
fn run_wsl(args: &[&str]) -> Option<String> {
    let child = hidden_command("wsl.exe")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let pid = child.id();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(Duration::from_secs(8)) {
        Ok(Ok(out)) => Some(decode_wsl_output(&out.stdout)),
        Ok(Err(_)) => None,
        Err(_) => {
            kill_pid(pid);
            None
        }
    }
}

fn kill_pid(pid: u32) {
    let _ = hidden_command("taskkill.exe")
        .args(["/PID", &pid.to_string(), "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Name of the default distro from `wsl --list --verbose` (the line marked with `*`).
pub fn parse_default_distro(list_verbose: &str) -> Option<String> {
    let line = list_verbose.lines().find(|l| l.trim().starts_with('*'))?;
    let name = line.trim().trim_start_matches('*').split_whitespace().next()?;
    Some(name.to_string()).filter(|n| !n.is_empty())
}

pub fn running_list_contains(running_quiet: &str, distro: &str) -> bool {
    let target = distro.to_lowercase();
    running_quiet.lines().any(|l| l.trim().to_lowercase() == target)
}

/// Whether the target WSL distro (or the default one) is running.
/// `None` = could not determine (the caller keeps reconnecting as before).
pub fn is_wsl_distro_running(distro: &str) -> Option<bool> {
    let mut target = distro.trim().to_string();
    if target.is_empty() {
        target = parse_default_distro(&run_wsl(&["--list", "--verbose"])?)?;
    }
    let running = run_wsl(&["--list", "--running", "--quiet"])?;
    Some(running_list_contains(&running, &target))
}

/// Worker process of the WSL2 utility VM: `vmmem` (older builds) or `vmmemWSL` (newer ones).
pub fn is_wsl_vm_process_name(exe: &str) -> bool {
    let name = exe.trim().to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    name == "vmmem" || name == "vmmemwsl"
}

/// Cheap check that never spawns `wsl.exe` (which must not boot the distro either): whether the
/// WSL2 VM process exists. `None` off Windows or when the process list cannot be read.
pub fn wsl_vm_process_running() -> Option<bool> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
        };
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut found = false;
            let mut ok = Process32FirstW(snap, &mut entry) != 0;
            while ok {
                let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                if is_wsl_vm_process_name(&String::from_utf16_lossy(&entry.szExeFile[..len])) {
                    found = true;
                    break;
                }
                ok = Process32NextW(snap, &mut entry) != 0;
            }
            CloseHandle(snap);
            Some(found)
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// While the island waits for WSL: ask `wsl.exe --list --running` only when the VM process is up
/// (or unknown), plus a full probe every `full_every` ticks in case the VM process is renamed.
pub fn should_probe_wsl(vm_running: Option<bool>, ticks_since_probe: u32, full_every: u32) -> bool {
    vm_running != Some(false) || ticks_since_probe >= full_every
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_the_wsl_vm_process() {
        assert!(is_wsl_vm_process_name("vmmem"));
        assert!(is_wsl_vm_process_name("vmmemWSL"));
        assert!(is_wsl_vm_process_name("VmmemWSL.exe"));
        assert!(!is_wsl_vm_process_name("vmmemCmZygote"));
        assert!(!is_wsl_vm_process_name("wsl.exe"));
        assert!(!is_wsl_vm_process_name(""));
    }

    #[test]
    fn probes_wsl_only_when_the_vm_is_up_or_on_the_slow_fallback() {
        assert!(!should_probe_wsl(Some(false), 0, 12));
        assert!(!should_probe_wsl(Some(false), 11, 12));
        assert!(should_probe_wsl(Some(false), 12, 12));
        assert!(should_probe_wsl(Some(true), 0, 12));
        assert!(should_probe_wsl(None, 0, 12));
    }

    #[test]
    fn converts_drive_and_unc_paths() {
        assert_eq!(
            to_wsl_path(r"C:\Program Files\Win Dynamic Island\collector\index.mjs"),
            "/mnt/c/Program Files/Win Dynamic Island/collector/index.mjs"
        );
        assert_eq!(
            to_wsl_path(r"\\wsl.localhost\Ubuntu\home\henri\x\index.mjs"),
            "/home/henri/x/index.mjs"
        );
        assert_eq!(to_wsl_path(r"\\wsl$\Ubuntu-22.04\home\a.mjs"), "/home/a.mjs");
        assert_eq!(to_wsl_path(r"\\?\D:\apps\index.mjs"), "/mnt/d/apps/index.mjs");
        assert_eq!(
            to_wsl_path(r"\\?\UNC\wsl.localhost\Ubuntu\home\henri\index.mjs"),
            "/home/henri/index.mjs"
        );
        assert_eq!(to_wsl_path("/home/henri/dev/collector/index.mjs"), "/home/henri/dev/collector/index.mjs");
    }

    #[test]
    fn decodes_utf16_and_utf8() {
        let utf16: Vec<u8> = "\u{feff}* Ubuntu    Running   2\r\n"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(decode_wsl_output(&utf16), "* Ubuntu    Running   2\r\n");
        assert_eq!(decode_wsl_output("Ubuntu\n".as_bytes()), "Ubuntu\n");
        assert_eq!(decode_wsl_output(b""), "");
    }

    #[test]
    fn parses_wsl_lists() {
        let verbose = "  NAME      STATE           VERSION\r\n* Ubuntu    Running         2\r\n  Debian    Stopped         2\r\n";
        assert_eq!(parse_default_distro(verbose).as_deref(), Some("Ubuntu"));
        assert!(running_list_contains("Ubuntu\r\n", "ubuntu"));
        assert!(!running_list_contains("", "Ubuntu"));
        assert!(!running_list_contains("Debian\r\n", "Ubuntu"));
    }

    #[test]
    fn validates_time_zones() {
        assert!(is_valid_time_zone("America/Sao_Paulo"));
        assert!(is_valid_time_zone("Etc/GMT+3"));
        assert!(is_valid_time_zone("UTC"));
        assert!(!is_valid_time_zone("America/Sao Paulo"));
        assert!(!is_valid_time_zone("$(rm -rf)"));
        assert!(!is_valid_time_zone(""));
    }

    #[test]
    fn wsl_args_use_dash_e_and_never_double_dash() {
        let cmd = build_bash_cmd("/mnt/c/x/index.mjs", 180_000, None);
        let args = wsl_args("", &cmd);
        assert_eq!(&args[..3], &["-e", "bash", "-lc"]);
        assert!(!args.iter().any(|a| a == "--"));
        let with_distro = wsl_args(" Ubuntu ", &cmd);
        assert_eq!(&with_distro[..3], &["-d", "Ubuntu", "-e"]);
    }

    #[test]
    fn bash_cmd_has_no_then_semicolon_and_quotes_the_path() {
        let cmd = build_bash_cmd(r#"/mnt/c/Users/A "B"/Win Dynamic Island/collector/index.mjs"#, 180_000, Some("America/Sao_Paulo"));
        for bad in ["then;", "do;", "else;"] {
            assert!(!cmd.contains(bad), "{bad} in {cmd}");
        }
        assert!(cmd.ends_with(r#"TZ=America/Sao_Paulo ISLAND_POLL_MS=180000 exec node "/mnt/c/Users/A \"B\"/Win Dynamic Island/collector/index.mjs""#));
    }

    #[cfg(unix)]
    #[test]
    fn bash_cmd_passes_bash_syntax_check() {
        let cmd = build_bash_cmd("/mnt/c/Users/henri/AppData/Local/Win Dynamic Island/collector/index.mjs", 180_000, Some("UTC"));
        let out = Command::new("bash").args(["-n", "-c", &cmd]).output().expect("bash");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
}
