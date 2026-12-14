//! OpenVPN profillerine bağlanma. openconnect'ten farklı olarak ayrı bir kimlik doğrulama
//! adımı yok: kullanıcı adı, şifre ve OTP cevabı tünelle birlikte ağ uzantısına gider ve
//! OpenVPN 3 çekirdeği sunucuya kendisi iletir.
//!
//! Sunucu dinamik challenge (CRV1, ör. ikinci faktör) isterse uzantı bağlantıyı işaretli bir
//! hatayla bitirir; burada kullanıcıya sorulur (ya da TOTP üretilir) ve cevapla tekrar bağlanılır.

use vpnhub_proto::ovpn;

use crate::auth::{self, AuthUi};
use crate::profiles::Profile;
use crate::{totp, tunnel_client};

/// Uzantının dinamik challenge hatasının başı (OpenVPNTunnel.challengeMarker)
pub const CHALLENGE_MARKER: &str = "OVPN_DYNAMIC_CHALLENGE ";

/// Kayıtlı sırlar (Keychain); None ise sorulur
pub struct Secrets {
    pub password: Option<String>,
    pub totp_secret: Option<String>,
}

/// Uzantının hata metnini kullanıcıya gösterilecek hale getirir (CRV1 çerezi görünmesin)
pub fn display_error(e: &str) -> String {
    if e.starts_with(CHALLENGE_MARKER) {
        "Sunucu ek doğrulama istedi; yeniden bağlanın".into()
    } else {
        e.to_string()
    }
}

fn ask(ui: &dyn AuthUi, profile: &Profile, text: &str, secret: bool) -> Result<String, String> {
    if ui.cancelled() {
        return Err(auth::CANCELLED.into());
    }
    let prompt = auth::Prompt {
        profile_id: profile.id.clone(),
        profile_name: profile.name.clone(),
        text: text.to_string(),
        secret,
        options: Vec::new(),
        context: Vec::new(),
    };
    ui.ask(prompt).ok_or_else(|| auth::CANCELLED.to_string())
}

/// OTP: TOTP anahtarı kayıtlıysa kod üretilir, değilse sorulur
fn challenge_response(ui: &dyn AuthUi, profile: &Profile, secrets: &Secrets, text: &str, echo: bool) -> Result<String, String> {
    if let Some(secret) = &secrets.totp_secret {
        ui.log(&format!("\"{text}\" için TOTP kodu üretildi"));
        return totp::current_code(secret);
    }
    let label = if text.trim().is_empty() { "Doğrulama kodu" } else { text.trim() };
    ask(ui, profile, label, !echo)
}

pub fn connect(config: &str, profile: &Profile, secrets: Secrets, ui: &dyn AuthUi) -> Result<(), String> {
    let summary = ovpn::validate(config)?;

    let username = (!profile.username.is_empty()).then(|| profile.username.clone());
    let (username, password) = if summary.auth_user_pass {
        let user = match username {
            Some(u) => u,
            None => ask(ui, profile, "Kullanıcı adı", false)?,
        };
        let pass = match secrets.password.clone() {
            Some(p) => p,
            None => ask(ui, profile, "Şifre", true)?,
        };
        (Some(user), Some(pass))
    } else {
        (None, None)
    };
    let response = match &summary.static_challenge {
        Some(text) if summary.auth_user_pass => Some(challenge_response(ui, profile, &secrets, text, summary.static_challenge_echo)?),
        _ => None,
    };
    let key_password = if summary.key_password_required { Some(ask(ui, profile, "Özel anahtar parolası", true)?) } else { None };

    let attempt = |response: Option<&str>, cookie: Option<&str>| {
        tunnel_client::connect(&tunnel_client::ConnectRequest {
            url: "",
            cookie: "",
            protocol: ovpn::PROTOCOL,
            servercert: "",
            routes: profile.routes.join(","),
            dns_domains: profile.dns_domains.join(","),
            profile_id: &profile.id,
            profile_name: &profile.name,
            openvpn: Some(tunnel_client::OpenVpnRequest {
                server: &summary.remote,
                config,
                username: username.as_deref(),
                password: password.as_deref(),
                response,
                dynamic_cookie: cookie,
                key_password: key_password.as_deref(),
            }),
        })
        .map(|_| ())
    };

    match attempt(response.as_deref(), None) {
        Err(e) if e.starts_with(CHALLENGE_MARKER) => {
            let cookie = e[CHALLENGE_MARKER.len()..].trim().to_string();
            let challenge = ovpn::parse_dynamic_challenge(&cookie).ok_or("Sunucunun ek doğrulama isteği okunamadı")?;
            ui.log("Sunucu ek doğrulama istedi");
            let answer = challenge_response(ui, profile, &secrets, &challenge.text, challenge.echo)?;
            attempt(Some(&answer), Some(&cookie)).map_err(|e| display_error(&e))
        }
        other => other,
    }
}
