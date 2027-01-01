//! GitHub Releases update checks, release-note formatting, download and
//! installer hand-off. Network work runs on short-lived worker threads and
//! reports back through the UI channel.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::ui::about;

pub const USER_AGENT: &str = "NearMount";
const MAX_JSON_BYTES: u64 = 2 * 1024 * 1024;
const MAX_CHECKSUM_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub latest_version: String,
    pub download_url: String,
    pub checksums_url: String,
    pub file_name: String,
    pub file_size: u64,
    pub expected_sha256: String,
    pub release_notes: String,
}

#[derive(Debug, Clone)]
pub enum UpdateEvent {
    Checked {
        user_initiated: bool,
        result: Result<Option<UpdateInfo>, String>,
    },
    DownloadProgress(f64),
    Downloaded(Result<PathBuf, String>),
}

pub fn releases_api_url() -> String {
    if let Ok(custom) = std::env::var("NEARMOUNT_UPDATE_API_URL") {
        let custom = custom.trim();
        if !custom.is_empty() {
            return custom.to_string();
        }
    }
    format!(
        "https://api.github.com/repos/{}/releases/latest",
        about::UPDATE_REPOSITORY
    )
}

/// Preference persisted next to the other NearMount user data.
#[derive(Debug, Clone)]
pub struct UpdatePreferences {
    path: PathBuf,
    skip_startup_prompt: bool,
}

impl UpdatePreferences {
    pub fn load() -> Self {
        let path = preferences_path();
        let skip_startup_prompt = fs::read_to_string(&path)
            .ok()
            .and_then(|text| parse_preferences(&text))
            .unwrap_or(false);
        Self {
            path,
            skip_startup_prompt,
        }
    }

    pub fn skip_startup_prompt(&self) -> bool {
        self.skip_startup_prompt
    }

    pub fn set_skip_startup_prompt(&mut self, value: bool) {
        if self.skip_startup_prompt == value {
            return;
        }
        self.skip_startup_prompt = value;
        crate::paths::ensure_parent(&self.path);
        let _ = fs::write(&self.path, format_preferences(value));
    }
}

fn preferences_path() -> PathBuf {
    crate::paths::data_file("update-preferences.json")
}

fn parse_preferences(text: &str) -> Option<bool> {
    serde_json::from_str::<Value>(text)
        .ok()?
        .get("skipStartupPrompt")?
        .as_bool()
}

fn format_preferences(skip: bool) -> String {
    format!("{{\"skipStartupPrompt\":{skip}}}\n")
}

pub fn spawn_check(tx: Sender<UpdateEvent>, user_initiated: bool) {
    thread::spawn(move || {
        let result = check_for_update();
        let _ = tx.send(UpdateEvent::Checked {
            user_initiated,
            result,
        });
    });
}

pub fn check_for_update() -> Result<Option<UpdateInfo>, String> {
    let url = releases_api_url();
    let agent = http_agent();
    let response = agent
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(http_error)?;
    let mut body = String::new();
    response
        .into_reader()
        .take(MAX_JSON_BYTES)
        .read_to_string(&mut body)
        .map_err(|e| crate::ui::language::format("Sunucu yanıtı okunamadı: {e}", &[&e.to_string()]))?;
    let Some(mut info) = parse_release(&body, about::VERSION)? else {
        return Ok(None);
    };
    if info.download_url.is_empty() {
        return Err("Bu sürümde Windows yükleyicisi (.msi veya Setup.exe) bulunmamaktadır.".to_string());
    }
    info.expected_sha256 = fetch_expected_sha256(&agent, &info)?;
    Ok(Some(info))
}

fn fetch_expected_sha256(agent: &ureq::Agent, info: &UpdateInfo) -> Result<String, String> {
    if !info.checksums_url.starts_with("https://") {
        return Err("Güncelleme doğrulanamadı: SHA-256 özet dosyası bu sürümde bulunmuyor.".to_string());
    }
    let response = agent
        .get(&info.checksums_url)
        .set("Accept", "text/plain, application/octet-stream")
        .call()
        .map_err(http_error)?;
    let mut body = String::new();
    response
        .into_reader()
        .take(MAX_CHECKSUM_BYTES)
        .read_to_string(&mut body)
        .map_err(|e| format!("SHA-256 özet dosyası okunamadı: {e}"))?;
    parse_checksums(&body, &info.file_name)
        .ok_or_else(|| "Güncelleme doğrulanamadı: yükleyicinin SHA-256 özeti bulunamadı.".to_string())
}

fn valid_sha256(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase();
    if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Some(value)
    } else {
        None
    }
}

pub fn parse_checksums(text: &str, file_name: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let hash = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim_start();
        let name = rest.strip_prefix('*').unwrap_or(rest).trim();
        if name == file_name {
            if let Some(hash) = valid_sha256(hash) {
                return Some(hash);
            }
        }
    }
    None
}

fn http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .user_agent(USER_AGENT)
        .build()
}

fn http_error(error: ureq::Error) -> String {
    match error {
        ureq::Error::Status(code, _) => crate::ui::language::format("Sunucu yanıtı HTTP {code}", &[&code.to_string()]),
        ureq::Error::Transport(transport) => transport.to_string(),
    }
}

pub fn parse_release(json: &str, current_version: &str) -> Result<Option<UpdateInfo>, String> {
    let root: Value =
        serde_json::from_str(json).map_err(|e| crate::ui::language::format("GitHub yanıtı okunamadı: {e}", &[&e.to_string()]))?;
    let tag = root
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if tag.is_empty() {
        return Err("Sürüm etiketi bulunamadı.".to_string());
    }
    let latest_version = strip_version_prefix(tag);
    if !is_newer(latest_version, current_version) {
        return Ok(None);
    }
    let raw_notes = root.get("body").and_then(Value::as_str).unwrap_or("");
    let release_notes = format_release_notes(raw_notes, latest_version);

    let mut msi: Option<(String, String, u64)> = None;
    let mut exe: Option<(String, String, u64)> = None;
    let mut checksums_url = String::new();
    if let Some(assets) = root.get("assets").and_then(Value::as_array) {
        for asset in assets {
            let name = asset
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let url = asset
                .get("browser_download_url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let size = asset.get("size").and_then(Value::as_u64).unwrap_or(0);
            let lower = name.to_ascii_lowercase();
            if url.is_empty() {
                continue;
            }
            if lower == "sha256sums.txt" && checksums_url.is_empty() {
                checksums_url = url.clone();
            }
            if lower.ends_with(".msi") && msi.is_none() {
                msi = Some((name, url, size));
            } else if lower.ends_with(".exe")
                && (lower.contains("setup")
                    || lower.contains("installer")
                    || lower.contains("kurulum"))
                && exe.is_none()
            {
                exe = Some((name, url, size));
            }
        }
    }
    let (file_name, download_url, file_size) = msi.or(exe).unwrap_or_default();

    Ok(Some(UpdateInfo {
        latest_version: latest_version.to_string(),
        download_url,
        checksums_url,
        file_name,
        file_size,
        expected_sha256: String::new(),
        release_notes,
    }))
}

fn strip_version_prefix(value: &str) -> &str {
    value.trim().trim_start_matches(['v', 'V'])
}

fn version_parts(value: &str) -> Option<Vec<u64>> {
    let core = strip_version_prefix(value)
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    if core.is_empty() {
        return None;
    }
    let mut parts: Vec<u64> = core
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect::<Option<Vec<u64>>>()?;
    while parts.len() < 3 {
        parts.push(0);
    }
    Some(parts)
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (version_parts(latest), version_parts(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

pub fn format_release_notes(markdown: &str, version: &str) -> String {
    if markdown.trim().is_empty() {
        return String::new();
    }
    let normalized = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let start = skip_release_title(&lines, version);
    let mut kept: Vec<String> = Vec::new();
    let mut fenced = false;
    for line in &lines[start..] {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            kept.push(line.trim_end().to_string());
        } else {
            kept.push(format_prose(line));
        }
    }
    join_notes(kept)
}

fn skip_release_title(lines: &[&str], version: &str) -> usize {
    let bare = strip_version_prefix(version);
    if bare.is_empty() {
        return 0;
    }
    for (index, line) in lines.iter().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let is_title = heading_text(line)
            .is_some_and(|heading| heading.to_lowercase().contains(&bare.to_lowercase()));
        return if is_title { index + 1 } else { 0 };
    }
    0
}

fn heading_text(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.starts_with(' ') {
        return None;
    }
    Some(rest[1..].trim_end().to_string())
}

fn strip_bullet(line: &str) -> String {
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
    {
        return format!("• {}", rest);
    }
    line.to_string()
}

fn strip_inline(line: &str) -> String {
    let mut without_links = String::new();
    let chars: Vec<char> = line.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] == '[' {
            if let Some(close) = (index + 1..chars.len()).find(|&i| chars[i] == ']') {
                if close + 1 < chars.len() && chars[close + 1] == '(' {
                    if let Some(end) = (close + 2..chars.len()).find(|&i| chars[i] == ')') {
                        for &ch in &chars[index + 1..close] {
                            without_links.push(ch);
                        }
                        index = end + 1;
                        continue;
                    }
                }
            }
        }
        without_links.push(chars[index]);
        index += 1;
    }
    without_links
        .replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .trim_end()
        .to_string()
}

fn format_prose(line: &str) -> String {
    if let Some(heading) = heading_text(line) {
        return heading;
    }
    strip_inline(&strip_bullet(line))
}

fn join_notes(lines: Vec<String>) -> String {
    let mut output = String::new();
    let mut previous_blank = true;
    for line in lines {
        let blank = line.is_empty();
        if blank && previous_blank {
            continue;
        }
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(&line);
        previous_blank = blank;
    }
    output.trim_end().to_string()
}

pub fn spawn_download(info: UpdateInfo, tx: Sender<UpdateEvent>) {
    thread::spawn(move || {
        let progress_tx = tx.clone();
        let result = download_update(&info, |fraction| {
            let _ = progress_tx.send(UpdateEvent::DownloadProgress(fraction));
        });
        let _ = tx.send(UpdateEvent::Downloaded(result));
    });
}

fn download_update(info: &UpdateInfo, mut progress: impl FnMut(f64)) -> Result<PathBuf, String> {
    if info.download_url.is_empty() {
        return Err(
            "Bu sürümde Windows yükleyicisi (.msi veya Setup.exe) bulunmamaktadır.".to_string(),
        );
    }
    if !info.download_url.starts_with("https://") {
        return Err("Güncelleme doğrulanamadı: indirme adresi güvenli değil.".to_string());
    }
    let expected_sha256 = valid_sha256(&info.expected_sha256)
        .ok_or_else(|| "Güncelleme doğrulanamadı: SHA-256 özeti bulunamadı.".to_string())?;
    let safe_name = Path::new(&info.file_name)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "Yükleyici dosya adı geçersizdir.".to_string())?;
    let directory = crate::paths::temp_dir();
    fs::create_dir_all(&directory).map_err(|e| crate::ui::language::format("Geçici klasör oluşturulamadı: {e}", &[&e.to_string()]))?;
    let path = directory.join(safe_name);

    let agent = http_agent();
    let response = agent.get(&info.download_url).call().map_err(http_error)?;
    let total = if info.file_size > 0 {
        info.file_size
    } else {
        response
            .header("Content-Length")
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0)
    };
    let mut reader = response.into_reader();
    let mut file = fs::File::create(&path).map_err(|e| crate::ui::language::format("Dosya oluşturulamadı: {e}", &[&e.to_string()]))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut downloaded = 0u64;
    let mut last_reported = -1.0f64;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|e| crate::ui::language::format("İndirme kesildi: {e}", &[&e.to_string()]))?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .map_err(|e| crate::ui::language::format("Yükleyici yazılamadı: {e}", &[&e.to_string()]))?;
        hasher.update(&buffer[..read]);
        downloaded += read as u64;
        if total > 0 {
            let fraction = (downloaded as f64 / total as f64).min(1.0);
            if fraction - last_reported >= 0.01 || fraction >= 1.0 {
                progress(fraction);
                last_reported = fraction;
            }
        }
    }
    file.flush()
        .map_err(|e| crate::ui::language::format("Yükleyici kaydedilemedi: {e}", &[&e.to_string()]))?;
    drop(file);
    if info.file_size > 0 && downloaded != info.file_size {
        let _ = fs::remove_file(&path);
        return Err(crate::ui::language::format(
            "İndirilen dosya boyutu beklenenden farklı ({downloaded} / {} bayt).",
            &[&downloaded.to_string(), &info.file_size.to_string()],
        ));
    }
    let actual_sha256: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual_sha256 != expected_sha256 {
        let _ = fs::remove_file(&path);
        return Err(format!(
            "İndirilen yükleyicinin SHA-256 doğrulaması başarısız (beklenen {expected_sha256}, hesaplanan {actual_sha256})."
        ));
    }
    progress(1.0);
    Ok(path)
}

fn verify_file_sha256(path: &Path, expected_sha256: &str) -> Result<(), String> {
    let expected = valid_sha256(expected_sha256)
        .ok_or_else(|| "Güncelleme doğrulanamadı: SHA-256 özeti geçersiz.".to_string())?;
    let mut file = fs::File::open(path)
        .map_err(|e| crate::ui::language::format("Yükleyici açılamadı: {e}", &[&e.to_string()]))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|e| crate::ui::language::format("Yükleyici okunamadı: {e}", &[&e.to_string()]))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual != expected {
        return Err(format!(
            "Yükleyici bütünlük doğrulaması başarısız (beklenen {expected}, hesaplanan {actual})."
        ));
    }
    Ok(())
}

/// Returns the executable and silent-install arguments for a downloaded
/// Windows installer. Inno Setup installers must run unattended during an
/// in-app update; only the UAC prompt remains visible to the user.
fn installer_arguments(extension: &str, path: &Path) -> Option<(&'static str, String)> {
    match extension {
        "msi" => Some((
            "msiexec.exe",
            format!("/i \"{}\" /qn /norestart", path.display()),
        )),
        "exe" => Some((
            "inno",
            "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS".to_string(),
        )),
        _ => None,
    }
}

/// Starts the downloaded MSI/EXE installer elevated and unattended; the
/// caller closes the app once the installer has been handed off.
pub fn launch_installer(path: &Path, expected_sha256: &str) -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::HSTRING;

    verify_file_sha256(path, expected_sha256)?;
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (program, parameters) = installer_arguments(&extension, path)
        .ok_or_else(|| "Desteklenmeyen yükleyici türü.".to_string())?;
    let operation = HSTRING::from("runas");
    let program = if program == "inno" {
        HSTRING::from(path.to_string_lossy().as_ref())
    } else {
        HSTRING::from(program)
    };
    let parameters = HSTRING::from(parameters);
    let result = unsafe {
        ShellExecuteW(
            None,
            &operation,
            &program,
            &parameters,
            None,
            SW_SHOWNORMAL,
        )
    };
    if (result.0 as isize) <= 32 {
        return Err(crate::ui::language::format(
            "Yükleyici başlatılamadı (kod {}).",
            &[&(result.0 as isize).to_string()],
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("v1.0.1", "1.0.0"));
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("not-a-version", "1.0.0"));
    }

    #[test]
    fn release_asset_preference_and_notes() {
        let json = r###"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/NearMount/nearmount-windows/releases/tag/v0.2.0",
            "body": "## NearMount 0.2.0\n\n- Added **updates**\n- See [repo](https://example.com)\n",
            "assets": [
                {"name": "app.apk", "browser_download_url": "https://example.com/app.apk", "size": 10},
                {"name": "NearMount-Setup.exe", "browser_download_url": "https://example.com/setup.exe", "size": 20},
                {"name": "NearMount.msi", "browser_download_url": "https://example.com/app.msi", "size": 30},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.com/SHA256SUMS.txt", "size": 70}
            ]
        }"###;
        let info = parse_release(json, "0.1.0").expect("parse").expect("newer");
        assert_eq!(info.latest_version, "0.2.0");
        assert_eq!(info.download_url, "https://example.com/app.msi");
        assert_eq!(info.checksums_url, "https://example.com/SHA256SUMS.txt");
        assert_eq!(info.file_name, "NearMount.msi");
        assert_eq!(info.file_size, 30);
        assert_eq!(info.expected_sha256, "");
        assert_eq!(info.release_notes, "• Added updates\n• See repo");
    }

    #[test]
    fn checksum_parser_requires_exact_matching_file() {
        let hash = "fd94c4cece400ddea4eb9cdec8447c41e446a55065dd56d9cc14b8c97e939a1b";
        let text = format!("# comment\n{hash}  NearMount-Setup-0.1.0.exe\n");
        assert_eq!(
            parse_checksums(&text, "NearMount-Setup-0.1.0.exe"),
            Some(hash.to_string())
        );
        assert_eq!(parse_checksums(&text, "Other.exe"), None);
        assert_eq!(parse_checksums("not-a-hash  NearMount-Setup-0.1.0.exe", "NearMount-Setup-0.1.0.exe"), None);
        assert_eq!(parse_checksums("", "NearMount-Setup-0.1.0.exe"), None);
    }

    #[test]
    fn file_hash_verification_accepts_only_matching_digest() {
        use sha2::{Digest, Sha256};
        let path = std::env::temp_dir().join(format!("nearmount-updater-test-{}.bin", std::process::id()));
        std::fs::write(&path, b"verified installer bytes").unwrap();
        let digest: String = Sha256::digest(b"verified installer bytes")
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert!(verify_file_sha256(&path, &digest).is_ok());
        assert!(verify_file_sha256(&path, &"0".repeat(64)).is_err());
        assert!(verify_file_sha256(&path, "").is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn installer_launch_arguments_are_silent() {
        let exe = Path::new("C:/Temp/NearMount-Setup-0.1.0.exe");
        let (program, args) = installer_arguments("exe", exe).expect("exe supported");
        assert_eq!(program, "inno");
        assert!(args.contains("/VERYSILENT"));
        assert!(args.contains("/SUPPRESSMSGBOXES"));
        assert!(args.contains("/NORESTART"));
        assert!(args.contains("/CLOSEAPPLICATIONS"));

        let msi = Path::new("C:/Temp/NearMount.msi");
        let (program, args) = installer_arguments("msi", msi).expect("msi supported");
        assert_eq!(program, "msiexec.exe");
        assert!(args.contains("/qn"));
        assert!(args.contains("/norestart"));
        assert!(installer_arguments("zip", Path::new("C:/Temp/app.zip")).is_none());
    }

    #[test]
    fn preferences_roundtrip() {
        assert_eq!(parse_preferences(&format_preferences(true)), Some(true));
        assert_eq!(parse_preferences(&format_preferences(false)), Some(false));
        assert_eq!(parse_preferences("not json"), None);
    }
}
