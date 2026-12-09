use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use chrono::Utc;

use crate::agy_runner::{
    execute_usage_for_account, spawn_official_login_session, submit_official_login_code,
    OfficialLoginProcess,
};
use crate::models::{
    default_account_name, emails_match, AccountHealthStatus, AccountProxyConfig, AccountRecord,
    AccountTier, OfficialLoginCompleteResult, OfficialLoginStartResult, SourceFormat,
};
use crate::sandbox::{extract_oauth_from_sandbox, manager_sandbox_dir, provision_sandbox};
use crate::store::{save_pool, to_public_account, update_account_proxy};
use crate::t3_sync::{
    compute_live_status_for_account, inspect_t3_instances, read_active_agy_cli_email,
    set_account_as_agy_cli_default,
};

use super::{AppService, CompleteOfficialLoginInput, StartOfficialLoginInput};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OfficialLoginMode {
    New,
    Relogin,
}

impl OfficialLoginMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Relogin => "relogin",
        }
    }
}

pub(super) struct ActiveOfficialLoginSession {
    mode: OfficialLoginMode,
    account_id: Option<String>,
    expected_email: Option<String>,
    proxy: AccountProxyConfig,
    staging_dir: PathBuf,
    expires_at: chrono::DateTime<Utc>,
    process: OfficialLoginProcess,
}

impl AppService {
    fn drain_stale_login_sessions(
        map: &mut HashMap<String, ActiveOfficialLoginSession>,
        max_active_cap: Option<usize>,
    ) -> Vec<ActiveOfficialLoginSession> {
        let now = Utc::now();
        let expired_keys: Vec<String> = map
            .iter()
            .filter(|(_, session)| now > session.expires_at)
            .map(|(k, _)| k.clone())
            .collect();
        let mut evicted = Vec::new();
        for k in expired_keys {
            if let Some(session) = map.remove(&k) {
                evicted.push(session);
            }
        }
        if let Some(cap) = max_active_cap {
            while map.len() >= cap {
                let oldest_key = map
                    .iter()
                    .min_by_key(|(_, s)| s.expires_at)
                    .map(|(k, _)| k.clone());
                let Some(key) = oldest_key else {
                    break;
                };
                if let Some(session) = map.remove(&key) {
                    evicted.push(session);
                }
            }
        }
        evicted
    }

    async fn cleanup_login_sessions(sessions: Vec<ActiveOfficialLoginSession>) {
        for session in sessions {
            let staging_dir = session.staging_dir.clone();
            session.process.kill().await;
            if staging_dir.exists() {
                let _ = fs::remove_dir_all(&staging_dir);
            }
        }
    }

    pub async fn start_official_login(
        &self,
        input: StartOfficialLoginInput,
    ) -> Result<OfficialLoginStartResult, String> {
        let (dir, settings, mode, account_id, expected_email, proxy, resolved_proxy) = {
            let _guard = self.op_lock.lock().await;
            let (dir, settings, pool) = self.load_state().await?;

            let (mode, account_id, expected_email, proxy) = if let Some(ref raw_id) = input.account_id {
                let id = raw_id.trim();
                if id.is_empty() {
                    return Err("账号 ID 不能为空".to_string());
                }
                let acc = pool
                    .accounts
                    .iter()
                    .find(|a| a.id == id)
                    .ok_or_else(|| format!("未找到账号 {id}"))?;
                let expected = if !Self::is_synthetic_email(&acc.email) {
                    Some(acc.email.trim().to_ascii_lowercase())
                } else {
                    None
                };
                let effective_proxy = input.proxy.unwrap_or_else(|| acc.proxy.clone());
                (OfficialLoginMode::Relogin, Some(acc.id.clone()), expected, effective_proxy)
            } else {
                (
                    OfficialLoginMode::New,
                    None,
                    None,
                    input.proxy.unwrap_or_default(),
                )
            };

            let resolved_proxy = crate::proxy::resolve_account_proxy(&settings.global_proxy, &proxy)?;
            (dir, settings, mode, account_id, expected_email, proxy, resolved_proxy)
        };

        let session_id = uuid::Uuid::new_v4().to_string();
        let staging_id = format!("__login-{}", uuid::Uuid::new_v4().simple());
        let staging_dir = manager_sandbox_dir(&dir, &staging_id);

        let (process, auth_url) =
            match spawn_official_login_session(&staging_dir, &settings, &resolved_proxy).await {
                Ok(pair) => pair,
                Err(err) => {
                    if staging_dir.exists() {
                        let _ = fs::remove_dir_all(&staging_dir);
                    }
                    return Err(err);
                }
            };

        let expires_at = Utc::now() + chrono::Duration::minutes(10);
        let result = OfficialLoginStartResult {
            session_id: session_id.clone(),
            auth_url,
            mode: mode.as_str().to_string(),
            expected_email: expected_email.clone(),
            expires_at: expires_at.to_rfc3339(),
        };

        let evicted = {
            let mut guard = self.login_sessions.lock().await;
            let evicted = Self::drain_stale_login_sessions(&mut guard, Some(8));
            guard.insert(
                session_id,
                ActiveOfficialLoginSession {
                    mode,
                    account_id,
                    expected_email,
                    proxy,
                    staging_dir,
                    expires_at,
                    process,
                },
            );
            evicted
        };
        Self::cleanup_login_sessions(evicted).await;

        Ok(result)
    }

    pub async fn cancel_official_login(&self, session_id: &str) -> Result<bool, String> {
        let trimmed = session_id.trim();
        let (removed, evicted) = {
            let mut guard = self.login_sessions.lock().await;
            let evicted = Self::drain_stale_login_sessions(&mut guard, None);
            let removed = if trimmed.is_empty() {
                None
            } else {
                guard.remove(trimmed)
            };
            (removed, evicted)
        };
        let existed = removed.is_some();
        if let Some(session) = removed {
            Self::cleanup_login_sessions(vec![session]).await;
        }
        Self::cleanup_login_sessions(evicted).await;
        Ok(existed)
    }

    fn check_relogin_email_match(
        expected: Option<&str>,
        actual: Option<&str>,
    ) -> Result<(), String> {
        let Some(expected) = expected else {
            return Ok(());
        };
        match actual {
            Some(actual) if emails_match(actual, expected) => Ok(()),
            Some(actual) => Err(format!(
                "登录账号邮箱不匹配：当前账号为 {expected}，但本次登录返回了 {actual}"
            )),
            None => Err(format!(
                "未能确认登录邮箱与 {expected} 一致，为防止误覆盖已取消保存"
            )),
        }
    }

    fn merge_login_oauth(
        primary: &crate::models::OAuthMaterial,
        fallback: &crate::models::OAuthMaterial,
    ) -> crate::models::OAuthMaterial {
        let mut merged = primary.clone();
        if merged.refresh_token.trim().is_empty() {
            merged.refresh_token = fallback.refresh_token.clone();
        }
        if merged.client_id.is_none() {
            merged.client_id = fallback.client_id.clone();
        }
        if merged.client_secret.is_none() {
            merged.client_secret = fallback.client_secret.clone();
        }
        if merged.token_type.is_none() {
            merged.token_type = Some("Bearer".to_string());
        }
        if merged.refreshed_at.is_none() {
            merged.refreshed_at = Some(Utc::now().to_rfc3339());
        }
        merged
    }

    async fn persist_relogin_account(
        &self,
        target_id: Option<&str>,
        session_proxy: &AccountProxyConfig,
        mut merged_oauth: crate::models::OAuthMaterial,
        verify_acc: &AccountRecord,
        verified_email: Option<&str>,
        apply_usage_success: bool,
    ) -> Result<OfficialLoginCompleteResult, String> {
        let _guard = self.op_lock.lock().await;
        let (dir, mut settings, mut pool) = self.load_state().await?;

        let target_id = target_id.ok_or_else(|| "缺少重登目标账号 ID".to_string())?;
        if let Some(actual_email) = verified_email {
            let duplicate_other = pool
                .accounts
                .iter()
                .any(|a| a.id != target_id && emails_match(&a.email, actual_email));
            if duplicate_other {
                // Safe guard only triggers for legacy synthetic accounts upgrading email.
                let is_target_synthetic = pool
                    .accounts
                    .iter()
                    .find(|a| a.id == target_id)
                    .map(|a| Self::is_synthetic_email(&a.email))
                    .unwrap_or(false);
                if is_target_synthetic {
                    return Err(format!(
                        "号池中已存在邮箱为 {actual_email} 的账号，请先处理重复账号后再重登"
                    ));
                }
            }
        }

        let idx = pool
            .accounts
            .iter()
            .position(|a| a.id == target_id)
            .ok_or_else(|| format!("未找到账号 {target_id}"))?;

        let existing_cid = pool.accounts[idx].oauth.client_id.clone();
        let existing_csec = pool.accounts[idx].oauth.client_secret.clone();
        if merged_oauth.client_id.is_none() {
            merged_oauth.client_id = existing_cid;
        }
        if merged_oauth.client_secret.is_none() {
            merged_oauth.client_secret = existing_csec;
        }

        {
            let acc = &mut pool.accounts[idx];
            if Self::is_synthetic_email(&acc.email) {
                if let Some(actual_email) = verified_email {
                    let old_local = acc.email.split('@').next().map(str::to_string);
                    acc.email = actual_email.to_string();
                    if old_local.as_deref().is_some_and(|old| {
                        acc.alias
                            .as_deref()
                            .is_some_and(|a| a.trim().eq_ignore_ascii_case(old))
                    }) {
                        acc.alias = Some(default_account_name(actual_email, None));
                    }
                }
            }
            if !acc.locked && acc.proxy != *session_proxy {
                Self::maybe_record_custom_proxy(&dir, &mut settings, session_proxy)?;
                update_account_proxy(acc, session_proxy.clone());
            }
            acc.oauth = merged_oauth;
            if apply_usage_success {
                if verify_acc.tier != AccountTier::Unknown {
                    acc.tier = verify_acc.tier;
                }
                if !verify_acc.available_models.is_empty() {
                    acc.available_models = verify_acc.available_models.clone();
                }
                if let Some(ref q) = verify_acc.quota {
                    acc.quota = Some(q.clone());
                }
            } else if let Some(ref verify_quota) = verify_acc.quota {
                let checked_at = verify_quota.checked_at.clone();
                let quota = acc.quota.get_or_insert_with(|| crate::models::QuotaSnapshot {
                    checked_at: checked_at.clone(),
                    groups: Vec::new(),
                    raw_summary: None,
                    inferred_tier: None,
                    last_error: None,
                    last_error_status: None,
                });
                quota.checked_at = checked_at;
                quota.last_error = verify_quota.last_error.clone();
                quota.last_error_status = verify_quota.last_error_status;
            }
            acc.health_status = verify_acc.health_status;
            acc.health_message = verify_acc.health_message.clone();
            acc.updated_at = Utc::now().to_rfc3339();
        }

        let sandbox_dir = manager_sandbox_dir(&dir, &pool.accounts[idx].id);
        provision_sandbox(&sandbox_dir, &pool.accounts[idx], &settings)?;

        let t3_dir = PathBuf::from(&settings.t3_dir);
        let t3_resynced = Self::resync_existing_t3_binding(
            &dir,
            &t3_dir,
            &mut settings,
            &mut pool.accounts[idx],
            true,
        )?;

        let updated = pool.accounts[idx].clone();
        save_pool(&dir, &pool)?;

        let mut cli_default_updated = false;
        if let Some(active_cli) = read_active_agy_cli_email(self.cli_home.as_deref()) {
            if emails_match(&active_cli, &updated.email) {
                cli_default_updated =
                    set_account_as_agy_cli_default(&updated, self.cli_home.as_deref()).is_ok();
            }
        }

        let (t3_instances, _, _) =
            inspect_t3_instances(&t3_dir, &pool.accounts).unwrap_or_else(|_| (Vec::new(), 0, 0));
        let live = compute_live_status_for_account(&t3_dir, &updated, &t3_instances);
        let agy_cli_active_email = read_active_agy_cli_email(self.cli_home.as_deref());
        self.emit_state_changed("accounts_changed");
        Ok(OfficialLoginCompleteResult {
            mode: OfficialLoginMode::Relogin.as_str().to_string(),
            outcome: "updated".to_string(),
            account: to_public_account(&updated, &settings, live, agy_cli_active_email.as_deref()),
            t3_resynced,
            cli_default_updated,
        })
    }

    pub async fn complete_official_login(
        &self,
        input: CompleteOfficialLoginInput,
    ) -> Result<OfficialLoginCompleteResult, String> {
        // Validate non-empty single-line input before consuming the live login session.
        let normalized_input =
            crate::agy_runner::normalize_official_login_callback_input(&input.callback_input)?;
        let session_id = input.session_id.trim();
        if session_id.is_empty() {
            return Err("登录会话 ID 不能为空".to_string());
        }

        let (session, evicted) = {
            let mut guard = self.login_sessions.lock().await;
            let evicted = Self::drain_stale_login_sessions(&mut guard, None);
            let session = guard.remove(session_id);
            (session, evicted)
        };
        Self::cleanup_login_sessions(evicted).await;

        let session = session
            .ok_or_else(|| "登录会话不存在、已完成或已过期，请重新获取登录链接".to_string())?;

        if Utc::now() > session.expires_at {
            Self::cleanup_login_sessions(vec![session]).await;
            return Err("登录会话已过期，请重新获取登录链接".to_string());
        }

        let staging_dir = session.staging_dir.clone();
        if let Err(err) = submit_official_login_code(session.process, &normalized_input).await {
            if staging_dir.exists() {
                let _ = fs::remove_dir_all(&staging_dir);
            }
            return Err(err);
        }

        let extracted = extract_oauth_from_sandbox(&staging_dir);
        if staging_dir.exists() {
            let _ = fs::remove_dir_all(&staging_dir);
        }
        let (extracted_oauth, extracted_email) = extracted.ok_or_else(|| {
            "官方登录未生成有效 OAuth 凭据，请重试".to_string()
        })?;
        if extracted_oauth.refresh_token.trim().is_empty() {
            return Err("官方登录未返回 refresh_token，请重试".to_string());
        }

        if session.mode == OfficialLoginMode::Relogin {
            if let Some(actual_email) = extracted_email
                .as_deref()
                .filter(|e| !Self::is_synthetic_email(e))
            {
                Self::check_relogin_email_match(
                    session.expected_email.as_deref(),
                    Some(actual_email),
                )?;
            }
        }

        let (dir, settings) = {
            let _guard = self.op_lock.lock().await;
            let (dir, settings, _pool) = self.load_state().await?;
            (dir, settings)
        };

        let verify_id = format!("__login-verify-{}", uuid::Uuid::new_v4().simple());
        let mut verify_acc = AccountRecord {
            id: verify_id.clone(),
            email: extracted_email
                .clone()
                .unwrap_or_else(|| format!("{verify_id}@unknown.local")),
            label: None,
            alias: None,
            accent_color: None,
            notes: None,
            source_format: SourceFormat::Manual,
            source_account_id: None,
            tier: AccountTier::Unknown,
            tier_manual: false,
            disabled: false,
            locked: false,
            t3_apply_locked: false,
            health_status: AccountHealthStatus::Unchecked,
            health_message: None,
            proxy: session.proxy.clone(),
            oauth: extracted_oauth.clone(),
            quota: None,
            available_models: Vec::new(),
            last_probe: None,
            t3_binding: None,
            created_at: Utc::now().to_rfc3339(),
            updated_at: Utc::now().to_rfc3339(),
        };

        let usage_res = execute_usage_for_account(&dir, &settings, &mut verify_acc).await;
        let verify_dir = manager_sandbox_dir(&dir, &verify_id);
        if verify_dir.exists() {
            let _ = fs::remove_dir_all(&verify_dir);
        }

        let merged_oauth = Self::merge_login_oauth(&verify_acc.oauth, &extracted_oauth);
        let verified_email = if !Self::is_synthetic_email(&verify_acc.email) {
            Some(verify_acc.email.trim().to_ascii_lowercase())
        } else {
            extracted_email
                .clone()
                .filter(|e| !Self::is_synthetic_email(e))
        };

        if let Err(usage_err) = usage_res {
            if session.mode == OfficialLoginMode::Relogin
                && verify_acc.health_status == AccountHealthStatus::ValidationRequired
                && Self::check_relogin_email_match(
                    session.expected_email.as_deref(),
                    verified_email.as_deref(),
                )
                .is_ok()
            {
                let _ = self
                    .persist_relogin_account(
                        session.account_id.as_deref(),
                        &session.proxy,
                        merged_oauth,
                        &verify_acc,
                        verified_email.as_deref(),
                        false,
                    )
                    .await;
            }
            return Err(usage_err);
        }

        if session.mode == OfficialLoginMode::Relogin {
            Self::check_relogin_email_match(
                session.expected_email.as_deref(),
                verified_email.as_deref(),
            )?;
            return self
                .persist_relogin_account(
                    session.account_id.as_deref(),
                    &session.proxy,
                    merged_oauth,
                    &verify_acc,
                    verified_email.as_deref(),
                    true,
                )
                .await;
        }

        let _guard = self.op_lock.lock().await;
        let (dir, mut settings, mut pool) = self.load_state().await?;
        let email = match verified_email {
            Some(e) => e,
            None => {
                use sha2::{Digest, Sha256};
                let mut h = Sha256::new();
                h.update(merged_oauth.refresh_token.as_bytes());
                let hex_fp = hex::encode(h.finalize());
                format!("rt-{}@antigravity.local", &hex_fp[..8])
            }
        };
        let (account, t3_resynced, outcome) = self.persist_resolved_new_account(
            &dir,
            &mut settings,
            &mut pool,
            email,
            input.alias.as_deref(),
            input.accent_color.as_deref(),
            input.notes.as_deref(),
            input.locked,
            input.sync_to_t3,
            session.proxy,
            merged_oauth,
            verify_acc.tier,
            verify_acc.health_status,
            verify_acc.health_message,
            verify_acc.quota,
            verify_acc.available_models,
        )?;
        let mut cli_default_updated = false;
        if let Some(active_cli) = read_active_agy_cli_email(self.cli_home.as_deref()) {
            if emails_match(&active_cli, &account.email) {
                if let Some(stored) = pool.accounts.iter().find(|a| a.id == account.id) {
                    cli_default_updated =
                        set_account_as_agy_cli_default(stored, self.cli_home.as_deref()).is_ok();
                }
            }
        }
        self.emit_state_changed("accounts_changed");
        Ok(OfficialLoginCompleteResult {
            mode: OfficialLoginMode::New.as_str().to_string(),
            outcome,
            account,
            t3_resynced,
            cli_default_updated,
        })
    }
}
