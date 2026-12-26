//! Application localization driven by the language selected during Windows
//! installation (`HKCU\Software\YouTube Music\Language`), falling back to the
//! OS user UI language (`GetUserDefaultUILanguage`) for portable runs.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppLanguage {
    Turkish,
    English,
}

#[derive(Debug, Clone, Copy)]
pub struct UiStrings {
    pub tray_show_hide: &'static str,
    pub tray_close_to_tray: &'static str,
    pub tray_discord_rpc: &'static str,
    pub tray_quit: &'static str,
    pub btn_minimize: &'static str,
    pub btn_close: &'static str,
    pub rpc_listen_button: &'static str,
}

impl AppLanguage {
    pub fn strings(self) -> UiStrings {
        match self {
            AppLanguage::Turkish => UiStrings {
                tray_show_hide: "YouTube Music'i Göster / Gizle",
                tray_close_to_tray: "Kapatınca Tepsiye Küçült",
                tray_discord_rpc: "Discord Durumu (RPC)",
                tray_quit: "Çıkış",
                btn_minimize: "Küçült",
                btn_close: "Kapat",
                rpc_listen_button: "YouTube Music'te Dinle",
            },
            AppLanguage::English => UiStrings {
                tray_show_hide: "Show / Hide YouTube Music",
                tray_close_to_tray: "Close to Tray",
                tray_discord_rpc: "Discord Rich Presence",
                tray_quit: "Quit",
                btn_minimize: "Minimize",
                btn_close: "Close",
                rpc_listen_button: "Listen on YouTube Music",
            },
        }
    }

    pub fn from_code(raw: &str) -> Option<Self> {
        let base = raw.trim().split(['.', '@']).next().unwrap_or("");
        let lower = base.to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        if lower == "tr"
            || lower.starts_with("tr-")
            || lower.starts_with("tr_")
            || lower == "turkish"
        {
            return Some(Self::Turkish);
        }
        if lower == "en"
            || lower.starts_with("en-")
            || lower.starts_with("en_")
            || lower == "english"
        {
            return Some(Self::English);
        }
        None
    }
}

/// Detects the active app language:
/// 1. Installed language written by Inno Setup (`HKCU\Software\YouTube Music\Language`)
/// 2. Windows user UI language (`GetUserDefaultUILanguage`, primary lang `0x1F` = Turkish)
/// 3. Fallback to English
pub fn detect_language() -> AppLanguage {
    #[cfg(windows)]
    {
        if let Some(reg_lang) = read_installed_language_from_registry()
            && let Some(parsed) = AppLanguage::from_code(&reg_lang)
        {
            return parsed;
        }
        if is_windows_ui_turkish() {
            return AppLanguage::Turkish;
        }
    }
    #[cfg(unix)]
    {
        if let Some(lang) = read_unix_locale_language() {
            return lang;
        }
    }
    AppLanguage::English
}

#[cfg(unix)]
fn read_unix_locale_language() -> Option<AppLanguage> {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(key)
            && let Some(lang) = AppLanguage::from_code(&val)
        {
            return Some(lang);
        }
    }
    None
}

#[cfg(windows)]
fn read_installed_language_from_registry() -> Option<String> {
    use std::ffi::{OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::PCWSTR;

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    let subkey = to_wide(r"Software\YouTube Music");
    let value_name = to_wide("Language");

    let mut buf = [0u16; 64];
    let mut byte_len = (buf.len() * size_of::<u16>()) as u32;

    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value_name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast::<c_void>()),
            Some(&mut byte_len),
        )
    };

    if status != ERROR_SUCCESS {
        return None;
    }

    let u16_len = (byte_len as usize) / size_of::<u16>();
    let slice = &buf[..u16_len.min(buf.len())];
    let trimmed_len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16(&slice[..trimmed_len]).ok()
}

#[cfg(windows)]
fn is_windows_ui_turkish() -> bool {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    const LANG_TURKISH: u16 = 0x1F;
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    (lang_id & 0x03FF) == LANG_TURKISH
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inno_setup_and_bcp47_language_codes() {
        assert_eq!(
            AppLanguage::from_code("turkish"),
            Some(AppLanguage::Turkish)
        );
        assert_eq!(
            AppLanguage::from_code("Turkish"),
            Some(AppLanguage::Turkish)
        );
        assert_eq!(AppLanguage::from_code("tr"), Some(AppLanguage::Turkish));
        assert_eq!(AppLanguage::from_code("tr-TR"), Some(AppLanguage::Turkish));
        assert_eq!(
            AppLanguage::from_code("tr_TR.UTF-8"),
            Some(AppLanguage::Turkish)
        );
        assert_eq!(
            AppLanguage::from_code("tr_TR@euro"),
            Some(AppLanguage::Turkish)
        );

        assert_eq!(
            AppLanguage::from_code("english"),
            Some(AppLanguage::English)
        );
        assert_eq!(AppLanguage::from_code("en-US"), Some(AppLanguage::English));
        assert_eq!(
            AppLanguage::from_code("en_US.utf8"),
            Some(AppLanguage::English)
        );
        assert_eq!(AppLanguage::from_code(""), None);
        assert_eq!(AppLanguage::from_code("fr"), None);
    }

    #[test]
    fn provides_non_empty_localized_strings() {
        for lang in [AppLanguage::Turkish, AppLanguage::English] {
            let s = lang.strings();
            assert!(!s.tray_show_hide.is_empty());
            assert!(!s.tray_close_to_tray.is_empty());
            assert!(!s.tray_discord_rpc.is_empty());
            assert!(!s.tray_quit.is_empty());
            assert!(!s.btn_minimize.is_empty());
            assert!(!s.btn_close.is_empty());
            assert!(!s.rpc_listen_button.is_empty());
        }
    }
}
