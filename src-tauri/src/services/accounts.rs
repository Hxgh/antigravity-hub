use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;

use crate::adapters::{export_accounts, parse_import_payload};
use crate::agy_runner::{
    apply_usage_tier, execute_usage_for_account, infer_tier_from_quota_and_models,
};
use crate::models::{
    default_account_name, random_accent_color, AccountHealthStatus, AccountProxyConfig,
    AccountProxyMode, AccountRecord, AccountTier, AppSettings, DedupeStrategy, ExportFormat,
    ExportResult, ImportApplyResult, ImportPreviewItem, ImportPreviewResult, OAuthMaterial,
    PublicAccount, RtResolveResult, SourceFormat,
};
use crate::proxy::normalize_proxy_url;
use crate::sandbox::{manager_sandbox_dir, provision_sandbox};
use crate::store::{
    save_pool, save_settings, to_public_account, update_account_proxy, upsert_imported_accounts,
    upsert_imported_accounts_with_match, PoolFile,
};
use crate::t3_sync::{
    collect_accounts_from_t3, compute_live_status_for_account, discover_local_oauth_client_from_t3,
    inspect_t3_instances, merge_t3_imported_entry, read_active_agy_cli_email, remove_t3_instance,
    set_account_as_agy_cli_default, sync_account_to_t3, validate_accent_color, SyncT3Input,
};

use super::{
    AddManualAccountInput, AppService, BatchAccountActionResult, CachedResolvedRt, ResolveRtInput,
    UpdateAccountInput,
};

impl AppService {
    pub async fn import_from_t3(&self) -> Result<ImportApplyResult, String> {
        let _guard = self.op_lock.lock().await;
        let (dir, settings, mut pool) = self.load_state().await?;
        let t3_dir = PathBuf::from(&settings.t3_dir);

        let (entries, warnings) =
            collect_accounts_from_t3(&t3_dir, &settings.global_proxy.proxy_url)?;
        let mut added = 0usize;
        let mut updated = 0usize;
        for entry in entries {
            let (is_new, is_upd) = merge_t3_imported_entry(&mut pool.accounts, entry);
            if is_new {
                added += 1;
            } else if is_upd {
                updated += 1;
            }
        }
        save_pool(&dir, &pool)?;
        self.emit_state_changed("accounts_changed");

        let agy_cli_active_email = read_active_agy_cli_email(self.cli_home.as_deref());
        let (t3_instances, _, _) =
            inspect_t3_instances(&t3_dir, &pool.accounts).unwrap_or_else(|_| (Vec::new(), 0, 0));
        let public_accounts = pool
            .accounts
            .iter()
            .map(|acc| {
                let live = compute_live_status_for_account(&t3_dir, acc, &t3_instances);
                to_public_account(acc, &settings, live, agy_cli_active_email.as_deref())
            })
            .collect();

        Ok(ImportApplyResult {
            detected_format: SourceFormat::Manual,
            added,
            updated,
            skipped: 0,
            warnings,
            accounts: public_accounts,
        })
    }

    pub async fn preview_import(
        &self,
        raw_json: &str,
        explicit_format: Option<SourceFormat>,
    ) -> Result<ImportPreviewResult, String> {
        self.preview_import_payload(Some(raw_json), None, explicit_format, DedupeStrategy::Merge)
            .await
    }

    pub(crate) async fn preview_import_payload(
        &self,
        raw_json: Option<&str>,
        raw_json_files: Option<&[String]>,
        explicit_format: Option<SourceFormat>,
        strategy: DedupeStrategy,
    ) -> Result<ImportPreviewResult, String> {
        let parsed = parse_import_payload(raw_json, raw_json_files, explicit_format)?;
        let (_, _, mut pool) = self.load_state().await?;
        let existing_ids: HashSet<_> = pool.accounts.iter().map(|account| account.id.clone()).collect();

        // Simulate the import without saving so preview reflects repeated accounts in the batch.
        let mut items = Vec::with_capacity(parsed.accounts.len());
        upsert_imported_accounts_with_match(
            &mut pool,
            parsed.accounts,
            strategy,
            |acc, matched| {
                items.push(ImportPreviewItem {
                    email: acc.email.clone(),
                    label: acc.label.clone(),
                    alias: acc.alias.clone(),
                    source_format: acc.source_format,
                    tier: acc.tier,
                    disabled: acc.disabled,
                    has_refresh_token: !acc.oauth.refresh_token.trim().is_empty(),
                    has_access_token: acc
                        .oauth
                        .access_token
                        .as_ref()
                        .is_some_and(|s| !s.trim().is_empty()),
                    has_oauth_client: acc.oauth.client_id.is_some()
                        && acc.oauth.client_secret.is_some(),
                    token_preview: crate::models::mask_secret_preview(&acc.oauth.refresh_token),
                    already_exists: matched.is_some(),
                    existing_account_id: matched
                        .filter(|account| existing_ids.contains(&account.id))
                        .map(|account| account.id.clone()),
                });
            },
        );

        Ok(ImportPreviewResult {
            detected_format: parsed.detected_format,
            items,
            warnings: parsed.warnings,
        })
    }

    pub async fn apply_import(
        &self,
        raw_json: &str,
        explicit_format: Option<SourceFormat>,
        strategy: DedupeStrategy,
    ) -> Result<ImportApplyResult, String> {
        self.apply_import_payload(Some(raw_json), None, explicit_format, strategy)
            .await
    }

    pub(crate) async fn apply_import_payload(
        &self,
        raw_json: Option<&str>,
        raw_json_files: Option<&[String]>,
        explicit_format: Option<SourceFormat>,
        strategy: DedupeStrategy,
    ) -> Result<ImportApplyResult, String> {
        let parsed = parse_import_payload(raw_json, raw_json_files, explicit_format)?;
        let _guard = self.op_lock.lock().await;
        let (dir, mut settings, mut pool) = self.load_state().await?;
        let existing_ids: HashSet<String> = pool.accounts.iter().map(|a| a.id.clone()).collect();
        let mut overwritten_ids = HashSet::new();
        let (added, updated, skipped) = upsert_imported_accounts_with_match(
            &mut pool,
            parsed.accounts,
            strategy,
            |_, matched| {
                if strategy == DedupeStrategy::Merge {
                    if let Some(acc) = matched {
                        if existing_ids.contains(&acc.id) {
                            overwritten_ids.insert(acc.id.clone());
                        }
                    }
                }
            },
        );

        let t3_dir = PathBuf::from(&settings.t3_dir);
        let agy_cli_active_email = read_active_agy_cli_email(self.cli_home.as_deref());
        for acc in &mut pool.accounts {
            if overwritten_ids.contains(&acc.id) {
                let sandbox_dir = manager_sandbox_dir(&dir, &acc.id);
                let _ = provision_sandbox(&sandbox_dir, acc, &settings);
                if acc.t3_binding.is_some() {
                    let _ = Self::resync_existing_t3_binding(
                        &dir,
                        &t3_dir,
                        &mut settings,
                        acc,
                        true,
                    );
                }
                if let Some(ref cli_email) = agy_cli_active_email {
                    if cli_email.eq_ignore_ascii_case(&acc.email) {
                        let _ = set_account_as_agy_cli_default(acc, self.cli_home.as_deref());
                    }
                }
            }
        }
        save_pool(&dir, &pool)?;
        self.emit_state_changed("accounts_changed");

        let (t3_instances, _, _) =
            inspect_t3_instances(&t3_dir, &pool.accounts).unwrap_or_else(|_| (Vec::new(), 0, 0));
        let public_accounts = pool
            .accounts
            .iter()
            .map(|acc| {
                let live = compute_live_status_for_account(&t3_dir, acc, &t3_instances);
                to_public_account(acc, &settings, live, agy_cli_active_email.as_deref())
            })
            .collect();

        Ok(ImportApplyResult {
            detected_format: parsed.detected_format,
            added,
            updated,
            skipped,
            warnings: parsed.warnings,
            accounts: public_accounts,
        })
    }

    pub async fn export_pool(
        &self,
        account_ids: Option<Vec<String>>,
        format: ExportFormat,
        include_secrets: bool,
        confirmed_secret_export: bool,
    ) -> Result<ExportResult, String> {
        if include_secrets && !confirmed_secret_export {
            return Err("导出包含敏感凭据时必须明确完成二次确认".to_string());
        }
        if include_secrets && account_ids.as_ref().is_none_or(Vec::is_empty) {
            return Err("请先选择要导出完整凭据的账号".to_string());
        }
        let (_, _, pool) = self.load_state().await?;
        let selected: Vec<AccountRecord> = match account_ids {
            Some(ids) => pool
                .accounts
                .into_iter()
                .filter(|a| ids.iter().any(|id| id == &a.id))
                .collect(),
            _ => pool.accounts,
        };
        if selected.is_empty() {
            return Err("没有可导出的账号".to_string());
        }

        let json = export_accounts(&selected, format, include_secrets)?;
        let stamp = Utc::now().format("%Y%m%d-%H%M%S");
        let suggested_filename = if format == ExportFormat::Cockpit && include_secrets {
            format!("antigravity-accounts-{stamp}.json")
        } else {
            let suffix = if include_secrets { "full" } else { "redacted" };
            let fmt_name = match format {
                ExportFormat::Cpa => "cpa",
                ExportFormat::Cockpit => "cockpit",
                ExportFormat::Sub2api => "sub2api",
            };
            format!("antigravity-{fmt_name}-{suffix}-{stamp}.json")
        };
        Ok(ExportResult {
            format,
            include_secrets,
            account_count: selected.len(),
            json,
            suggested_filename,
        })
    }

    async fn resolve_rt_internal(
        dir: &Path,
        settings: &AppSettings,
        refresh_token: &str,
        proxy: AccountProxyConfig,
    ) -> Result<AccountRecord, String> {
        let rt = refresh_token.trim().to_string();
        if rt.is_empty() {
            return Err("Refresh Token 不能为空".to_string());
        }
        let temp_id = format!("__resolve-{}", uuid::Uuid::new_v4().simple());
        let mut temp_acc = AccountRecord {
            id: temp_id.clone(),
            email: format!("{temp_id}@unknown.local"),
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
            proxy,
            oauth: OAuthMaterial {
                refresh_token: rt,
                token_type: Some("Bearer".to_string()),
                ..Default::default()
            },
            quota: None,
            available_models: Vec::new(),
            last_probe: None,
            t3_binding: None,
            created_at: Utc::now().to_rfc3339(),
            updated_at: Utc::now().to_rfc3339(),
        };

        let usage_res = execute_usage_for_account(dir, settings, &mut temp_acc).await;
        let temp_dir = manager_sandbox_dir(dir, &temp_id);
        if temp_dir.exists() {
            let _ = fs::remove_dir_all(&temp_dir);
        }

        usage_res?;
        Ok(temp_acc)
    }

    fn rt_cache_key(refresh_token: &str) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(refresh_token.trim().as_bytes());
        hex::encode(h.finalize())
    }

    pub async fn resolve_rt_account(&self, input: ResolveRtInput) -> Result<RtResolveResult, String> {
        let _guard = self.op_lock.lock().await;
        let (_dir, settings, pool) = self.load_state().await?;
        let dir = PathBuf::from(&settings.data_dir);
        let proxy = input.proxy.unwrap_or_default();
        let _ = crate::proxy::resolve_account_proxy(&settings.global_proxy, &proxy)?;
        let rt_trimmed = input.refresh_token.trim().to_string();

        match Self::resolve_rt_internal(&dir, &settings, &rt_trimmed, proxy.clone()).await {
            Ok(acc) => {
                {
                    let mut cache = self.resolved_rt_cache.lock().await;
                    let now = Utc::now();
                    cache.retain(|_, v| now - v.resolved_at <= chrono::Duration::minutes(10));
                    if cache.len() >= 16 {
                        if let Some(oldest) = cache
                            .iter()
                            .min_by_key(|(_, v)| v.resolved_at)
                            .map(|(k, _)| k.clone())
                        {
                            cache.remove(&oldest);
                        }
                    }
                    cache.insert(
                        Self::rt_cache_key(&rt_trimmed),
                        CachedResolvedRt {
                            resolved_at: now,
                            proxy,
                            record: acc.clone(),
                        },
                    );
                }
                let real_email = if Self::is_synthetic_email(&acc.email) {
                    None
                } else {
                    Some(acc.email.clone())
                };
                let existing_match = pool.accounts.iter().find(|existing| {
                    real_email
                        .as_ref()
                        .is_some_and(|em| existing.email.eq_ignore_ascii_case(em))
                        || existing.oauth.refresh_token.trim() == rt_trimmed
                });
                let already_exists = existing_match.is_some();
                let existing_account_id = existing_match.map(|a| a.id.clone());
                let effective_email = real_email
                    .clone()
                    .or_else(|| existing_match.map(|a| a.email.clone()));
                let suggested_alias = effective_email
                    .as_deref()
                    .map(|e| default_account_name(e, None));
                let resolved = real_email.is_some();
                Ok(RtResolveResult {
                    resolved,
                    email: effective_email,
                    suggested_alias,
                    already_exists,
                    existing_account_id,
                    tier: acc.tier,
                    health_status: acc.health_status,
                    quota: acc.quota,
                    available_models: acc.available_models,
                    access_token: acc.oauth.access_token,
                    expiry: acc.oauth.expiry,
                    message: if already_exists {
                        Some("已识别账号：号池中已存在此账号，保存可覆盖更新凭据".to_string())
                    } else if resolved {
                        Some("已通过 RT 自动识别账号与额度".to_string())
                    } else {
                        Some("RT 验证通过；若未返回邮箱，可补充邮箱或直接保存".to_string())
                    },
                })
            }
            Err(err) => Err(err),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn persist_resolved_new_account(
        &self,
        dir: &Path,
        settings: &mut AppSettings,
        pool: &mut PoolFile,
        email: String,
        alias: Option<&str>,
        accent_color: Option<&str>,
        notes: Option<&str>,
        locked: Option<bool>,
        sync_to_t3: Option<bool>,
        proxy: AccountProxyConfig,
        mut oauth: OAuthMaterial,
        tier: AccountTier,
        health_status: AccountHealthStatus,
        health_message: Option<String>,
        quota: Option<crate::models::QuotaSnapshot>,
        models: Vec<crate::models::AccountModelInfo>,
    ) -> Result<(PublicAccount, bool, String), String> {
        let refresh_token = oauth.refresh_token.trim().to_string();
        Self::maybe_record_custom_proxy(dir, settings, &proxy)?;

        let used_colors: Vec<String> = pool
            .accounts
            .iter()
            .filter_map(|a| {
                a.accent_color
                    .clone()
                    .or_else(|| a.t3_binding.as_ref().map(|b| b.accent_color.clone()))
            })
            .collect();

        let normalized_color = match accent_color.map(str::trim).filter(|s| !s.is_empty()) {
            Some(c) => validate_accent_color(c)?,
            None => random_accent_color(&used_colors),
        };
        let display_alias = default_account_name(&email, alias);

        if oauth.token_type.is_none() {
            oauth.token_type = Some("Bearer".to_string());
        }

        let trimmed_notes = notes
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let incoming = crate::adapters::NormalizedImportAccount {
            email: email.clone(),
            label: None,
            alias: Some(display_alias.clone()),
            notes: trimmed_notes.clone(),
            source_format: SourceFormat::Manual,
            source_account_id: None,
            tier,
            disabled: false,
            health_status,
            health_message: health_message.clone(),
            proxy,
            oauth,
        };

        let (_added, updated, _skipped) =
            upsert_imported_accounts(pool, vec![incoming], DedupeStrategy::Merge);
        let is_overwrite = updated > 0;

        let idx = pool
            .accounts
            .iter()
            .position(|a| {
                a.email.eq_ignore_ascii_case(&email)
                    || (!refresh_token.is_empty() && a.oauth.refresh_token == refresh_token)
            })
            .ok_or_else(|| "创建账号失败".to_string())?;

        if !is_overwrite {
            pool.accounts[idx].alias = Some(display_alias.clone());
            pool.accounts[idx].accent_color = Some(normalized_color.clone());
            if let Some(is_locked) = locked {
                pool.accounts[idx].locked = is_locked;
            }
        } else {
            if pool.accounts[idx]
                .alias
                .as_deref()
                .map(str::trim)
                .is_none_or(|s| s.is_empty())
            {
                pool.accounts[idx].alias = Some(display_alias.clone());
            }
            if pool.accounts[idx]
                .accent_color
                .as_deref()
                .map(str::trim)
                .is_none_or(|s| s.is_empty())
            {
                pool.accounts[idx].accent_color = Some(normalized_color.clone());
            }
            if !pool.accounts[idx].locked {
                if let Some(note_val) = trimmed_notes {
                    pool.accounts[idx].notes = Some(note_val);
                }
            }
        }
        if !models.is_empty() {
            pool.accounts[idx].available_models = models;
        }
        if let Some(q) = quota {
            pool.accounts[idx].quota = Some(q);
            pool.accounts[idx].health_status = health_status;
            pool.accounts[idx].health_message = health_message;
        }
        if tier != AccountTier::Unknown {
            pool.accounts[idx].tier = tier;
        }
        let explicit_tier = pool.accounts[idx]
            .quota
            .as_ref()
            .and_then(|q| q.inferred_tier);
        apply_usage_tier(&mut pool.accounts[idx], explicit_tier);

        let sandbox_dir = manager_sandbox_dir(dir, &pool.accounts[idx].id);
        let _ = provision_sandbox(&sandbox_dir, &pool.accounts[idx], settings);

        let t3_dir = PathBuf::from(&settings.t3_dir);
        let mut t3_synced = false;
        if pool.accounts[idx].t3_binding.is_some() {
            t3_synced = Self::resync_existing_t3_binding(
                dir,
                &t3_dir,
                settings,
                &mut pool.accounts[idx],
                true,
            )?;
        } else if sync_to_t3 == Some(true) {
            if settings.default_oauth_client_id.is_none()
                || settings.default_oauth_client_secret.is_none()
            {
                if let Some((cid, csec)) = discover_local_oauth_client_from_t3(&t3_dir) {
                    settings.default_oauth_client_id = Some(cid);
                    settings.default_oauth_client_secret = Some(csec);
                    let _ = save_settings(dir, settings);
                }
            }
            let effective_alias = pool.accounts[idx]
                .alias
                .clone()
                .unwrap_or_else(|| display_alias.clone());
            let effective_color = pool.accounts[idx]
                .accent_color
                .clone()
                .unwrap_or_else(|| normalized_color.clone());
            let acc = &mut pool.accounts[idx];
            sync_account_to_t3(
                &t3_dir,
                settings,
                acc,
                SyncT3Input {
                    instance_id: None,
                    display_name: effective_alias,
                    accent_color: effective_color,
                    enabled: true,
                    sync_cache: true,
                    hidden_models: None,
                },
            )?;
            t3_synced = true;
        }

        let created = pool.accounts[idx].clone();
        save_pool(dir, pool)?;

        let (t3_instances, _, _) =
            inspect_t3_instances(&t3_dir, &pool.accounts).unwrap_or_else(|_| (Vec::new(), 0, 0));
        let live = compute_live_status_for_account(&t3_dir, &created, &t3_instances);
        let agy_cli_active_email = read_active_agy_cli_email(self.cli_home.as_deref());
        let outcome = if is_overwrite { "updated" } else { "added" }.to_string();
        Ok((
            to_public_account(&created, settings, live, agy_cli_active_email.as_deref()),
            t3_synced,
            outcome,
        ))
    }

    pub async fn add_manual_account(
        &self,
        input: AddManualAccountInput,
    ) -> Result<PublicAccount, String> {
        let refresh_token = input.refresh_token.trim().to_string();
        if refresh_token.is_empty() {
            return Err("Refresh Token 不能为空".to_string());
        }

        let _guard = self.op_lock.lock().await;
        let (dir, mut settings, mut pool) = self.load_state().await?;

        let proxy = input.proxy.unwrap_or_default();
        let _ = crate::proxy::resolve_account_proxy(&settings.global_proxy, &proxy)?;

        let provided_email = input
            .email
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .filter(|s| !s.is_empty());

        let cached_resolved = {
            let mut cache = self.resolved_rt_cache.lock().await;
            let key = Self::rt_cache_key(&refresh_token);
            let now = Utc::now();
            cache.retain(|_, v| now - v.resolved_at <= chrono::Duration::minutes(10));
            cache
                .get(&key)
                .filter(|entry| entry.proxy == proxy)
                .map(|entry| entry.record.clone())
        };

        let mut resolved_oauth: Option<OAuthMaterial> = cached_resolved.as_ref().map(|r| r.oauth.clone());
        let mut resolved_quota: Option<crate::models::QuotaSnapshot> =
            cached_resolved.as_ref().and_then(|r| r.quota.clone());
        let mut resolved_models: Vec<crate::models::AccountModelInfo> = cached_resolved
            .as_ref()
            .map(|r| r.available_models.clone())
            .unwrap_or_default();
        let mut resolved_tier = input.tier.unwrap_or(AccountTier::Unknown);
        if resolved_tier == AccountTier::Unknown {
            if let Some(ref cached) = cached_resolved {
                resolved_tier = cached.tier;
            }
        }
        let mut resolved_health = cached_resolved
            .as_ref()
            .map(|r| r.health_status)
            .unwrap_or(AccountHealthStatus::Unchecked);
        let mut resolved_health_msg: Option<String> =
            cached_resolved.as_ref().and_then(|r| r.health_message.clone());

        let email = match provided_email {
            Some(e) => {
                if !e.contains('@') {
                    return Err("请输入有效的账号邮箱".to_string());
                }
                e
            }
            None => {
                let resolved_acc = match cached_resolved {
                    Some(cached) => cached,
                    None => {
                        Self::resolve_rt_internal(&dir, &settings, &refresh_token, proxy.clone())
                            .await?
                    }
                };
                let next_email = if !resolved_acc.email.ends_with("@unknown.local")
                    && resolved_acc.email.contains('@')
                {
                    resolved_acc.email.clone()
                } else {
                    use sha2::{Digest, Sha256};
                    let mut h = Sha256::new();
                    h.update(refresh_token.as_bytes());
                    let hex_fp = hex::encode(h.finalize());
                    format!("rt-{}@antigravity.local", &hex_fp[..8])
                };
                resolved_oauth = Some(resolved_acc.oauth);
                resolved_quota = resolved_acc.quota;
                resolved_models = resolved_acc.available_models;
                if resolved_tier == AccountTier::Unknown {
                    resolved_tier = resolved_acc.tier;
                }
                resolved_health = resolved_acc.health_status;
                resolved_health_msg = resolved_acc.health_message;
                next_email
            }
        };

        if input.on_duplicate == Some(DedupeStrategy::Skip) {
            if let Some(existing) = pool.accounts.iter().find(|a| {
                (!Self::is_synthetic_email(&email) && a.email.eq_ignore_ascii_case(&email))
                    || a.oauth.refresh_token.trim() == refresh_token
            }) {
                return Err(format!(
                    "号池中已存在账号 {}，已按跳过策略中止未覆盖",
                    existing.email
                ));
            }
        }

        let mut oauth = resolved_oauth.unwrap_or_else(|| OAuthMaterial {
            refresh_token: refresh_token.clone(),
            access_token: input
                .access_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            token_type: Some("Bearer".to_string()),
            ..Default::default()
        });
        if oauth.refresh_token.trim().is_empty() {
            oauth.refresh_token = refresh_token;
        }

        let (account, _, _) = self.persist_resolved_new_account(
            &dir,
            &mut settings,
            &mut pool,
            email,
            input.alias.as_deref(),
            input.accent_color.as_deref(),
            input.notes.as_deref(),
            input.locked,
            input.sync_to_t3,
            proxy,
            oauth,
            resolved_tier,
            resolved_health,
            resolved_health_msg,
            resolved_quota,
            resolved_models,
        )?;
        if input.tier.is_some_and(|t| t != AccountTier::Unknown) {
            if let Some(stored) = pool.accounts.iter_mut().find(|a| a.id == account.id) {
                stored.tier_manual = true;
                save_pool(&dir, &pool)?;
            }
        }
        if let Some(active_cli) = read_active_agy_cli_email(self.cli_home.as_deref()) {
            if active_cli.eq_ignore_ascii_case(&account.email) {
                if let Some(stored) = pool.accounts.iter().find(|a| a.id == account.id) {
                    let _ = set_account_as_agy_cli_default(stored, self.cli_home.as_deref());
                }
            }
        }
        self.emit_state_changed("accounts_changed");
        Ok(account)
    }

    pub async fn update_account(&self, input: UpdateAccountInput) -> Result<PublicAccount, String> {
        let _guard = self.op_lock.lock().await;
        let (dir, mut settings, mut pool) = self.load_state().await?;

        let idx = pool
            .accounts
            .iter()
            .position(|a| a.id == input.id)
            .ok_or_else(|| format!("未找到账号 {}", input.id))?;

        let has_field_mutations = input.email.is_some()
            || input.alias.is_some()
            || input.accent_color.is_some()
            || input.label.is_some()
            || input.notes.is_some()
            || input.tier.is_some()
            || input.proxy.is_some();

        if pool.accounts[idx].locked && input.locked != Some(false) && has_field_mutations {
            return Err("账号处于锁定状态，请先解锁后再编辑".to_string());
        }

        let t3_dir = PathBuf::from(&settings.t3_dir);
        let mut t3_needs_resync = false;

        if let Some(proxy) = input.proxy {
            let _ = crate::proxy::resolve_account_proxy(&settings.global_proxy, &proxy)?;
            if proxy.mode == AccountProxyMode::Custom {
                if let Some(norm) = normalize_proxy_url(&proxy.proxy_url)? {
                    if !settings
                        .saved_proxies
                        .iter()
                        .any(|p| p.eq_ignore_ascii_case(&norm))
                    {
                        settings.saved_proxies.push(norm);
                        let _ = save_settings(&dir, &settings);
                    }
                }
            }
            update_account_proxy(&mut pool.accounts[idx], proxy);
            t3_needs_resync = true;
        }

        if let Some(email) = input.email {
            let normalized = email.trim().to_ascii_lowercase();
            if !normalized.is_empty() {
                if !normalized.contains('@') {
                    return Err("请输入有效的账号邮箱".to_string());
                }
                if !pool.accounts[idx].email.eq_ignore_ascii_case(&normalized) {
                    let duplicate_other = pool
                        .accounts
                        .iter()
                        .enumerate()
                        .any(|(i, other)| i != idx && other.email.trim().eq_ignore_ascii_case(&normalized));
                    if duplicate_other {
                        return Err(format!("号池中已存在邮箱为 {normalized} 的账号"));
                    }
                    pool.accounts[idx].email = normalized;
                    let _ = provision_sandbox(&manager_sandbox_dir(&dir, &pool.accounts[idx].id), &pool.accounts[idx], &settings);
                    t3_needs_resync = true;
                }
            }
        }
        let acc = &mut pool.accounts[idx];
        if let Some(alias) = input.alias {
            let t = alias.trim();
            acc.alias = Some(if t.is_empty() {
                default_account_name(&acc.email, None)
            } else {
                t.to_string()
            });
            t3_needs_resync = true;
        }
        if let Some(color) = input.accent_color {
            let trimmed = color.trim();
            if !trimmed.is_empty() {
                acc.accent_color = Some(validate_accent_color(trimmed)?);
                t3_needs_resync = true;
            }
        }
        if let Some(label) = input.label {
            let t = label.trim();
            acc.label = if t.is_empty() { None } else { Some(t.to_string()) };
        }
        if let Some(notes) = input.notes {
            let t = notes.trim();
            acc.notes = if t.is_empty() { None } else { Some(t.to_string()) };
        }
        if let Some(tier) = input.tier {
            if tier == AccountTier::Unknown {
                acc.tier_manual = false;
                acc.tier = infer_tier_from_quota_and_models(acc.quota.as_ref(), &acc.available_models)
                    .unwrap_or(AccountTier::Unknown);
            } else {
                acc.tier = tier;
                acc.tier_manual = true;
            }
        }
        if let Some(locked) = input.locked {
            acc.locked = locked;
            acc.updated_at = Utc::now().to_rfc3339();
        }
        if let Some(locked) = input.t3_apply_locked {
            acc.t3_apply_locked = locked;
        }
        if let Some(disabled) = input.disabled {
            Self::set_account_disabled_state(&t3_dir, acc, disabled)?;
        }

        if t3_needs_resync {
            let _ = Self::resync_existing_t3_binding(&dir, &t3_dir, &mut settings, acc, false)?;
        }

        acc.updated_at = Utc::now().to_rfc3339();
        let updated_clone = acc.clone();
        save_pool(&dir, &pool)?;
        self.emit_state_changed("accounts_changed");

        let (t3_instances, _, _) =
            inspect_t3_instances(&t3_dir, &pool.accounts).unwrap_or_else(|_| (Vec::new(), 0, 0));
        let live = compute_live_status_for_account(&t3_dir, &updated_clone, &t3_instances);
        let agy_cli_active_email = read_active_agy_cli_email(self.cli_home.as_deref());
        self.emit_state_changed("accounts_changed");
        Ok(to_public_account(
            &updated_clone,
            &settings,
            live,
            agy_cli_active_email.as_deref(),
        ))
    }

    pub async fn delete_account(
        &self,
        id: &str,
        also_remove_from_t3: bool,
    ) -> Result<(), String> {
        let _guard = self.op_lock.lock().await;
        let (dir, settings, mut pool) = self.load_state().await?;

        let idx = pool
            .accounts
            .iter()
            .position(|a| a.id == id)
            .ok_or_else(|| format!("未找到账号 {id}"))?;
        if pool.accounts[idx].locked {
            return Err("账号处于锁定状态，请先解锁后再删除".to_string());
        }
        if also_remove_from_t3 {
            if let Some(binding) = &pool.accounts[idx].t3_binding {
                let t3_dir = PathBuf::from(&settings.t3_dir);
                remove_t3_instance(&t3_dir, &binding.instance_id, true, None)?;
            }
        }

        let removed = pool.accounts.remove(idx);
        let sdir = manager_sandbox_dir(&dir, &removed.id);
        if sdir.exists() {
            let _ = fs::remove_dir_all(&sdir);
        }

        save_pool(&dir, &pool)?;
        self.emit_state_changed("accounts_changed");
        Ok(())
    }

    pub async fn batch_account_action(
        &self,
        ids: Vec<String>,
        action: &str,
        also_remove_from_t3: bool,
    ) -> Result<BatchAccountActionResult, String> {
        if ids.is_empty() {
            return Err("请先选择至少一个账号".to_string());
        }
        let _guard = self.op_lock.lock().await;
        let (dir, settings, mut pool) = self.load_state().await?;
        let t3_dir = PathBuf::from(&settings.t3_dir);
        let mut affected = 0usize;

        match action {
            "delete" => {
                if pool
                    .accounts
                    .iter()
                    .any(|a| ids.iter().any(|id| id == &a.id) && a.locked)
                {
                    return Err("账号处于锁定状态，请先解锁后再删除".to_string());
                }
                let mut remaining = Vec::with_capacity(pool.accounts.len());
                for acc in pool.accounts.drain(..) {
                    if ids.iter().any(|id| id == &acc.id) {
                        if also_remove_from_t3 {
                            if let Some(binding) = &acc.t3_binding {
                                remove_t3_instance(&t3_dir, &binding.instance_id, true, None)?;
                            }
                        }
                        let sdir = manager_sandbox_dir(&dir, &acc.id);
                        if sdir.exists() {
                            let _ = fs::remove_dir_all(&sdir);
                        }
                        affected += 1;
                    } else {
                        remaining.push(acc);
                    }
                }
                pool.accounts = remaining;
            }
            "disable" => {
                let now = Utc::now().to_rfc3339();
                for acc in &mut pool.accounts {
                    if ids.iter().any(|id| id == &acc.id) && !acc.disabled {
                        Self::set_account_disabled_state(&t3_dir, acc, true)?;
                        acc.updated_at = now.clone();
                        affected += 1;
                    }
                }
            }
            "enable" => {
                let now = Utc::now().to_rfc3339();
                for acc in &mut pool.accounts {
                    if ids.iter().any(|id| id == &acc.id) && acc.disabled {
                        Self::set_account_disabled_state(&t3_dir, acc, false)?;
                        acc.updated_at = now.clone();
                        affected += 1;
                    }
                }
            }
            other => return Err(format!("不支持的批量操作: {other}")),
        }

        save_pool(&dir, &pool)?;
        self.emit_state_changed("accounts_changed");
        Ok(BatchAccountActionResult {
            affected,
            action: action.to_string(),
        })
    }
}
