//! Navigation guard and URL allowlist for YouTube Music + Google SSO / 2FA flows.

use url::Url;

pub const YTMUSIC_HOME_URL: &str = "https://music.youtube.com/";

/// Exact hosts always permitted to load inside the main YouTube Music WebView.
const ALLOWED_EXACT_HOSTS: &[&str] = &[
    "music.youtube.com",
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "accounts.youtube.com",
    "consent.youtube.com",
    "apis.google.com",
    "accounts.gstatic.com",
    "ssl.gstatic.com",
    "www.gstatic.com",
    "families.google.com",
    "notifications.google.com",
    "passwords.google.com",
    "www.recaptcha.net",
    "recaptcha.net",
];

/// Regional Google auth/account subdomain prefixes (`<prefix>.google.<tld>`),
/// e.g. `accounts.google.com`, `accounts.google.com.tr`, `accounts.google.co.uk`.
///
/// During Google 2-Step Verification (2FA), Google redirects through the user's
/// country-specific `accounts.google.<ccTLD>/accounts/SetSID` before returning
/// to `music.youtube.com`. Blocking those regional domains leaves the WebView
/// stuck on "Loading..." while kicking the redirect out to the default browser.
const GOOGLE_AUTH_SUBDOMAINS: &[&str] = &[
    "accounts",
    "myaccount",
    "consent",
    "gds",
    "ogs",
    "id",
    "signin",
];

/// Path prefixes on `google.<tld>` / `www.google.<tld>` used during Google SSO,
/// 2FA `SetSID` cookie-sync hops, consent, and reCAPTCHA verification.
const GOOGLE_ROOT_AUTH_PATH_PREFIXES: &[&str] = &[
    "/accounts",
    "/signin",
    "/servicelogin",
    "/checkcookie",
    "/setsid",
    "/o/oauth2",
    "/gsi/",
    "/recaptcha",
    "/_/",
];

/// Returns `true` when `raw_url` points to an `https://music.youtube.com` origin.
pub fn is_ytmusic_origin(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    parsed.scheme() == "https"
        && parsed
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("music.youtube.com"))
}

/// Returns `true` when `raw_url` belongs to an allowed in-app HTTPS origin
/// permitted to send window-chrome IPC commands.
pub fn is_allowed_ipc_origin(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    is_allowed_host(&lower) || is_google_root_auth_url(&lower, parsed.path())
}

/// Returns `true` when `raw_url` should stay inside the app WebView.
pub fn should_allow_in_app(raw_url: &str) -> bool {
    let trimmed = raw_url.trim();
    if trimmed.eq_ignore_ascii_case("about:blank") {
        return true;
    }

    let Ok(parsed) = Url::parse(trimmed) else {
        return false;
    };

    match parsed.scheme() {
        "blob" => trimmed
            .strip_prefix("blob:")
            .is_some_and(is_allowed_ipc_origin),
        "https" => {
            let Some(host) = parsed.host_str() else {
                return false;
            };
            let lower = host.to_ascii_lowercase();
            is_allowed_host(&lower) || is_google_root_auth_url(&lower, parsed.path())
        }
        _ => false,
    }
}

/// Returns `true` when a disallowed navigation should be handed off to the
/// system's default web browser.
///
/// Only `http://` and `https://` URLs are opened externally (never `file://`,
/// `javascript:`, or arbitrary shell protocols).
pub fn should_open_externally(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    matches!(parsed.scheme(), "https" | "http") && !should_allow_in_app(raw_url)
}

/// Returns `true` for Google authentication/account popup URLs that should be
/// allowed to open as WebView popups if triggered by Google Sign-In / 2FA.
pub fn is_auth_popup_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();

    if matches!(
        lower.as_str(),
        "accounts.youtube.com" | "consent.youtube.com" | "apis.google.com" | "accounts.gstatic.com"
    ) {
        return true;
    }

    is_regional_google_auth_host(&lower) || is_google_root_auth_url(&lower, parsed.path())
}

fn is_allowed_host(lower_host: &str) -> bool {
    ALLOWED_EXACT_HOSTS.contains(&lower_host) || is_regional_google_auth_host(lower_host)
}

fn is_regional_google_auth_host(lower_host: &str) -> bool {
    for prefix in GOOGLE_AUTH_SUBDOMAINS {
        if let Some(rest) = lower_host.strip_prefix(prefix)
            && let Some(tld) = rest.strip_prefix(".google.")
            && is_valid_google_tld(tld)
        {
            return true;
        }
    }
    false
}

fn is_google_root_auth_url(lower_host: &str, path: &str) -> bool {
    let tld = if let Some(rest) = lower_host.strip_prefix("www.google.") {
        rest
    } else if let Some(rest) = lower_host.strip_prefix("google.") {
        rest
    } else {
        return false;
    };

    if !is_valid_google_tld(tld) {
        return false;
    }

    let lower_path = path.to_ascii_lowercase();
    GOOGLE_ROOT_AUTH_PATH_PREFIXES
        .iter()
        .any(|prefix| lower_path.starts_with(prefix))
}

/// Validates a Google domain suffix like `com`, `de`, `fr`, `com.tr`, `co.uk`,
/// `com.br`, `co.jp` while strictly rejecting spoofed domains like `evil.com`.
fn is_valid_google_tld(tld: &str) -> bool {
    if tld == "com" {
        return true;
    }
    // Single 2-letter ccTLD (e.g. `de`, `fr`, `it`, `nl`, `ru`, `pl`)
    if tld.len() == 2 && tld.bytes().all(|b| b.is_ascii_lowercase()) {
        return true;
    }
    // Two-label regional TLD (e.g. `com.tr`, `co.uk`, `com.au`, `co.jp`, `com.br`)
    if let Some((first, second)) = tld.split_once('.') {
        let valid_first = matches!(first, "com" | "co");
        let valid_second = second.len() == 2 && second.bytes().all(|b| b.is_ascii_lowercase());
        return valid_first && valid_second;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_ytmusic_and_google_auth_hosts_including_regional_2fa_hops() {
        assert!(should_allow_in_app("https://music.youtube.com/"));
        assert!(should_allow_in_app(
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ"
        ));
        assert!(should_allow_in_app(
            "https://accounts.google.com/v3/signin/identifier"
        ));
        assert!(should_allow_in_app(
            "https://accounts.google.com.tr/accounts/SetSID?ssdc=1&continue=https%3A%2F%2Fmusic.youtube.com%2F"
        ));
        assert!(should_allow_in_app(
            "https://accounts.google.co.uk/accounts/SetSID"
        ));
        assert!(should_allow_in_app(
            "https://accounts.google.de/v3/signin/challenge/dp"
        ));
        assert!(should_allow_in_app(
            "https://www.google.com.tr/accounts/SetSID?continue=https://music.youtube.com/"
        ));
        assert!(should_allow_in_app(
            "https://www.google.com/accounts/CheckCookie?continue=https://music.youtube.com/"
        ));
        assert!(should_allow_in_app(
            "https://accounts.youtube.com/accounts/SetSID"
        ));
        assert!(should_allow_in_app("https://youtube.com/signin"));
        assert!(should_allow_in_app("https://myaccount.google.com/"));
        assert!(should_allow_in_app("https://consent.youtube.com/m"));
        assert!(should_allow_in_app("https://consent.google.com.tr/m"));
        assert!(should_allow_in_app(
            "https://www.youtube.com/signin?action_handle_signin=true"
        ));
        assert!(should_allow_in_app("https://ogs.google.com/widget/app"));
        assert!(should_allow_in_app("about:blank"));
        assert!(should_allow_in_app("blob:https://music.youtube.com/1234"));
    }

    #[test]
    fn blocks_external_and_spoofed_hosts_from_in_app() {
        assert!(!should_allow_in_app("https://github.com/example"));
        assert!(!should_allow_in_app("https://open.spotify.com/"));
        assert!(!should_allow_in_app("https://music.youtube.com.evil.com/"));
        assert!(!should_allow_in_app("https://evilmusic.youtube.com/"));
        assert!(!should_allow_in_app("https://accounts.google.evil.com/"));
        assert!(!should_allow_in_app("https://accounts.google.com.evil/"));
        assert!(!should_allow_in_app("https://www.google.com/search?q=test"));
        assert!(!should_allow_in_app(
            "https://support.google.com/youtubemusic"
        ));
        assert!(!should_allow_in_app("file:///C:/Windows/System32/cmd.exe"));
        assert!(!should_allow_in_app("javascript:alert(1)"));
        assert!(!should_allow_in_app(
            "data:text/html,<script>alert(1)</script>"
        ));
        assert!(!should_allow_in_app("http://music.youtube.com/"));
        assert!(!should_allow_in_app("blob:https://evil.example/1234"));
        assert!(!should_allow_in_app("blob:null/1234"));
    }

    #[test]
    fn validates_ipc_origins() {
        assert!(is_ytmusic_origin("https://music.youtube.com/"));
        assert!(is_ytmusic_origin("https://music.youtube.com/watch?v=abc"));
        assert!(!is_ytmusic_origin("http://music.youtube.com/"));
        assert!(!is_ytmusic_origin("https://accounts.google.com/"));
        assert!(!is_ytmusic_origin("https://music.youtube.com.evil.com/"));

        assert!(is_allowed_ipc_origin("https://music.youtube.com/"));
        assert!(is_allowed_ipc_origin(
            "https://accounts.google.com.tr/accounts/SetSID"
        ));
        assert!(is_allowed_ipc_origin(
            "https://www.google.com/accounts/CheckCookie"
        ));
        assert!(!is_allowed_ipc_origin("http://music.youtube.com/"));
        assert!(!is_allowed_ipc_origin("https://www.google.com/search?q=x"));
        assert!(!is_allowed_ipc_origin("https://evil.example/"));
        assert!(!is_allowed_ipc_origin("about:blank"));
        assert!(!is_allowed_ipc_origin("https://accounts.google.org.uk/"));
    }

    #[test]
    fn opens_only_external_http_https_urls_in_browser() {
        assert!(should_open_externally("https://github.com/"));
        assert!(should_open_externally("http://example.com/path"));
        assert!(should_open_externally(
            "https://support.google.com/youtubemusic"
        ));
        assert!(should_open_externally(
            "https://www.google.com/search?q=ytm"
        ));

        // Allowed in-app URLs (including 2FA regional SetSID) must NOT open externally.
        assert!(!should_open_externally("https://music.youtube.com/"));
        assert!(!should_open_externally("https://accounts.google.com/"));
        assert!(!should_open_externally(
            "https://accounts.google.com.tr/accounts/SetSID"
        ));

        // Non-web schemes must never be handed to shell opener.
        assert!(!should_open_externally("file:///C:/Windows/win.ini"));
        assert!(!should_open_externally("javascript:void(0)"));
        assert!(!should_open_externally("mailto:test@example.com"));
    }

    #[test]
    fn detects_auth_popup_urls() {
        assert!(is_auth_popup_url(
            "https://accounts.google.com/o/oauth2/auth"
        ));
        assert!(is_auth_popup_url(
            "https://accounts.google.com.tr/accounts/SetSID"
        ));
        assert!(is_auth_popup_url(
            "https://accounts.youtube.com/accounts/CheckConnection"
        ));
        assert!(!is_auth_popup_url("https://music.youtube.com/"));
        assert!(!is_auth_popup_url("https://example.com/"));
    }
}
