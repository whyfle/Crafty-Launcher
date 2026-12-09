use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::Duration;

// Standard public Azure AD client ID for Minecraft launchers (e.g. Prism/HMCL-style device code).
// Users can also override this with their own Azure App Registration Client ID in Settings.
pub const DEFAULT_MS_CLIENT_ID: &str = "c36a9fb6-4f2a-41ff-90bd-ae7cc92031eb";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MicrosoftAccount {
    pub username: String,
    pub uuid: String,
    pub mc_access_token: String,
    pub ms_refresh_token: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceCodeResponse {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct MsTokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct XboxAuthResponse {
    #[serde(rename = "Token")]
    token: String,
    #[serde(rename = "DisplayClaims")]
    display_claims: XboxDisplayClaims,
}

#[derive(Debug, Deserialize)]
struct XboxDisplayClaims {
    xui: Vec<XboxXui>,
}

#[derive(Debug, Deserialize)]
struct XboxXui {
    uhs: String,
}

#[derive(Debug, Deserialize)]
struct McLoginResponse {
    access_token: String,
}

#[derive(Debug, Deserialize)]
struct McProfileResponse {
    id: String,
    name: String,
}

pub async fn start_device_code(client: &Client, client_id: &str) -> Result<DeviceCodeResponse> {
    let cid = if client_id.trim().is_empty() {
        DEFAULT_MS_CLIENT_ID
    } else {
        client_id.trim()
    };

    let resp = client
        .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode")
        .form(&[
            ("client_id", cid),
            ("scope", "XboxLive.signin offline_access"),
        ])
        .send()
        .await
        .context("Failed to request Microsoft device code")?;

    if !resp.status().is_success() {
        let text = resp.text().await.unwrap_or_default();
        return Err(anyhow!("Microsoft device code error: {text}"));
    }

    resp.json::<DeviceCodeResponse>()
        .await
        .context("Failed to parse device code response")
}

pub async fn poll_device_code_and_login(
    client: &Client,
    client_id: &str,
    dc: &DeviceCodeResponse,
) -> Result<MicrosoftAccount> {
    let cid = if client_id.trim().is_empty() {
        DEFAULT_MS_CLIENT_ID
    } else {
        client_id.trim()
    };

    let interval = dc.interval.unwrap_or(5).max(2);
    let max_attempts = (dc.expires_in / interval).max(1);

    let mut ms_access_token = None;
    let mut ms_refresh_token = None;

    for _ in 0..max_attempts {
        tokio::time::sleep(Duration::from_secs(interval)).await;

        let resp = client
            .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", cid),
                ("device_code", &dc.device_code),
            ])
            .send()
            .await?;

        let tok: MsTokenResponse = resp.json().await?;
        if let (Some(at), Some(rt)) = (tok.access_token, tok.refresh_token) {
            ms_access_token = Some(at);
            ms_refresh_token = Some(rt);
            break;
        }

        match tok.error.as_deref() {
            Some("authorization_pending") | Some("slow_down") => continue,
            Some(err) => {
                let desc = tok.error_description.unwrap_or_default();
                return Err(anyhow!("Microsoft sign-in failed ({err}): {desc}"));
            }
            None => return Err(anyhow!("Unexpected token response from Microsoft")),
        }
    }

    let at = ms_access_token.ok_or_else(|| anyhow!("Microsoft sign-in timed out"))?;
    let rt = ms_refresh_token.unwrap_or_default();
    complete_xbox_mc_login(client, &at, rt).await
}

pub async fn refresh_microsoft_account(
    client: &Client,
    client_id: &str,
    refresh_token: &str,
) -> Result<MicrosoftAccount> {
    let cid = if client_id.trim().is_empty() {
        DEFAULT_MS_CLIENT_ID
    } else {
        client_id.trim()
    };

    let resp = client
        .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", cid),
            ("refresh_token", refresh_token),
            ("scope", "XboxLive.signin offline_access"),
        ])
        .send()
        .await?;

    let tok: MsTokenResponse = resp.json().await?;
    let at = tok
        .access_token
        .ok_or_else(|| anyhow!("Failed to refresh Microsoft token"))?;
    let rt = tok
        .refresh_token
        .unwrap_or_else(|| refresh_token.to_string());

    complete_xbox_mc_login(client, &at, rt).await
}

async fn complete_xbox_mc_login(
    client: &Client,
    ms_access_token: &str,
    ms_refresh_token: String,
) -> Result<MicrosoftAccount> {
    // 1. Xbox Live
    let xbl_body = serde_json::json!({
        "Properties": {
            "AuthMethod": "RPS",
            "SiteName": "user.auth.xboxlive.com",
            "RpsTicket": format!("d={ms_access_token}")
        },
        "RelyingParty": "http://auth.xboxlive.com",
        "TokenType": "JWT"
    });

    let xbl: XboxAuthResponse = client
        .post("https://user.auth.xboxlive.com/user/authenticate")
        .json(&xbl_body)
        .send()
        .await?
        .error_for_status()
        .context("Xbox Live authentication failed")?
        .json()
        .await?;

    // 2. XSTS
    let xsts_body = serde_json::json!({
        "Properties": {
            "SandboxId": "RETAIL",
            "UserTokens": [xbl.token]
        },
        "RelyingParty": "rp://api.minecraftservices.com/",
        "TokenType": "JWT"
    });

    let xsts_resp = client
        .post("https://xsts.auth.xboxlive.com/xsts/authorize")
        .json(&xsts_body)
        .send()
        .await?;

    if !xsts_resp.status().is_success() {
        let text = xsts_resp.text().await.unwrap_or_default();
        return Err(anyhow!("XSTS authorization failed: {text}"));
    }

    let xsts: XboxAuthResponse = xsts_resp.json().await?;
    let uhs = xsts
        .display_claims
        .xui
        .first()
        .map(|x| x.uhs.as_str())
        .ok_or_else(|| anyhow!("Missing Xbox userhash"))?;

    // 3. Minecraft Services login
    let mc_login_body = serde_json::json!({
        "identityToken": format!("XBL3.0 x={uhs};{}", xsts.token)
    });

    let mc_login: McLoginResponse = client
        .post("https://api.minecraftservices.com/authentication/login_with_xbox")
        .json(&mc_login_body)
        .send()
        .await?
        .error_for_status()
        .context("Minecraft Services login failed")?
        .json()
        .await?;

    // 4. Minecraft Profile
    let profile: McProfileResponse = client
        .get("https://api.minecraftservices.com/minecraft/profile")
        .bearer_auth(&mc_login.access_token)
        .send()
        .await?
        .error_for_status()
        .context("Failed to fetch Minecraft profile (does this account own Minecraft?)")?
        .json()
        .await?;

    Ok(MicrosoftAccount {
        username: profile.name,
        uuid: profile.id,
        mc_access_token: mc_login.access_token,
        ms_refresh_token,
    })
}
