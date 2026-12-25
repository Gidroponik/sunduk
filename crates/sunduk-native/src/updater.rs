//! New versions: asking GitHub and running the installer.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Where new versions come from, as `owner/name` on GitHub. Without it the program does not go
/// online, and everything about updates is hidden.
pub const REPOSITORY: Option<&str> = Some("Gidroponik/sunduk");

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn home_page(repository: &str) -> String {
    format!("https://github.com/{repository}")
}

#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub version: String,
    installer_url: String,
    installer_name: String,
}

/// The newer version, if there is one.
pub fn check() -> Result<Option<Update>, String> {
    let Some(repository) = REPOSITORY else { return Ok(None) };
    let latest = format!("https://api.github.com/repos/{repository}/releases/latest");
    let json = curl(&["--max-time", "12", "-H", "Accept: application/vnd.github+json", &latest])?;
    parse(&json, VERSION, repository)
}

/// Windows 10 and 11 come with curl. It starts many times faster than PowerShell.
fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
        .join(r"System32\curl.exe");
    let output = Command::new(exe)
        .args(["--fail", "--silent", "--show-error", "--location", "--proto", "=https"])
        .args(["--user-agent", "Sunduk"])
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|err| err.to_string())?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

fn parse(json: &[u8], current: &str, repository: &str) -> Result<Option<Update>, String> {
    let trusted = format!("{}/", home_page(repository));
    let release: serde_json::Value = serde_json::from_slice(json).map_err(|err| err.to_string())?;
    let tag = release["tag_name"].as_str().ok_or("no version in the answer")?;
    let version = tag.trim_start_matches(['v', 'V']);
    if numbers(version) <= numbers(current) {
        return Ok(None);
    }
    let installer = release["assets"].as_array().into_iter().flatten().find_map(|asset| {
        let name = asset["name"].as_str()?;
        let lower = name.to_lowercase();
        let url = asset["browser_download_url"].as_str()?;
        (lower.contains("windows") && lower.ends_with("-setup.exe") && url.starts_with(&trusted))
            .then(|| (url.to_owned(), name.to_owned()))
    });
    Ok(installer.map(|(installer_url, installer_name)| Update {
        version: version.to_owned(),
        installer_url,
        installer_name,
    }))
}

/// `1.10.2-beta` as numbers. Text that is not a version is older than any version.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split(['-', '+']).next()?.split('.');
    let major = parts.next()?.parse().ok()?;
    let mut rest = || parts.next().map_or(Some(0), |part| part.parse().ok());
    Some([major, rest()?, rest()?])
}

/// The page to get the new version from by hand. Only for a portable copy: the installer would put
/// the new version somewhere else and leave this one as it is.
pub fn download_page() -> Option<String> {
    let installed = std::env::current_exe()
        .is_ok_and(|program| program.with_file_name("Uninstall.exe").is_file());
    let repository = REPOSITORY.filter(|_| !installed)?;
    Some(format!("{}/releases/latest", home_page(repository)))
}

/// Downloads the installer and starts it. The program must close right after this.
pub fn install(update: &Update) -> Result<(), String> {
    let name = Path::new(&update.installer_name).file_name().ok_or("bad installer name")?;
    let installer = std::env::temp_dir().join(name);
    let path = installer.to_string_lossy().into_owned();
    curl(&["--max-time", "600", "--output", &path, &update.installer_url])?;

    let quote = |text: &str| text.replace('\'', "''");
    let program = std::env::current_exe().map_err(|err| err.to_string())?;
    let (path, program) = (quote(&path), quote(&program.to_string_lossy()));
    // The installer has to replace this file, so it waits for the program to close first.
    let script = format!(
        "Start-Sleep -Milliseconds 900; \
         $p = Start-Process -FilePath '{path}' -ArgumentList '/S' -Wait -PassThru; \
         Remove-Item -LiteralPath '{path}' -Force -ErrorAction SilentlyContinue; \
         if ($p.ExitCode -eq 0) {{ Start-Process -FilePath '{program}' }}"
    );
    Command::new("powershell.exe")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|err| err.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(numbers("0.10.0") > numbers("0.9.9"));
        assert!(numbers("1.0") > numbers("0.9.9"));
        assert_eq!(numbers("0.3.0-beta"), numbers("0.3"));
        assert!(numbers("nightly") < numbers("0.0.1"));
    }

    #[test]
    fn only_a_newer_installer_from_the_project_is_offered() {
        let release = |tag: &str, url: &str| {
            serde_json::json!({
                "tag_name": tag,
                "assets": [{ "name": "Sunduk-windows-x64-setup.exe", "browser_download_url": url }],
            })
            .to_string()
        };
        let parse = |json: &str| parse(json.as_bytes(), "0.4.0", "owner/program");
        let good = format!("{}/releases/download/v9.0.0/setup.exe", home_page("owner/program"));
        let update = parse(&release("v9.0.0", &good)).unwrap().unwrap();
        assert_eq!(update.version, "9.0.0");
        assert_eq!(parse(&release("v0.4.0", &good)), Ok(None));
        let foreign = release("v9.0.0", "https://example.com/setup.exe");
        assert_eq!(parse(&foreign), Ok(None));
        assert!(parse("{}").is_err());
    }
}
