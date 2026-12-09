use crate::models::{CreatedWebDeviceResult, WebServerConfig, WebServerStatus};
use crate::store::save_settings;
use crate::web_server::{
    is_device_session_token, normalize_web_origin, validate_and_normalize_web_server_config,
    AuthenticatedDevice, PAIRING_TTL,
};

use super::{AppService, AuthLoginResult, AuthStatusResult, ServiceError, WebPairingResult};

impl AppService {
    pub async fn get_web_server_status(
        &self,
        current_token: Option<&str>,
    ) -> Result<WebServerStatus, String> {
        let (_dir, settings, _pool) = self.load_state().await?;
        Ok(self
            .web_manager
            .build_status(&settings.web_server, &self.sessions, current_token)
            .await)
    }

    pub async fn update_web_server_config(
        &self,
        cfg: WebServerConfig,
        current_token: Option<&str>,
    ) -> Result<WebServerStatus, String> {
        let _guard = self.op_lock.lock().await;
        let (dir, mut settings, _pool) = self.load_state().await?;
        let normalized = validate_and_normalize_web_server_config(cfg)?;
        if current_token.is_some()
            && (normalized.allow_lan != settings.web_server.allow_lan
                || normalized.bind_host != settings.web_server.bind_host
                || normalized.port != settings.web_server.port)
        {
            return Err("请在 Hub 桌面端修改监听地址、端口或局域网开关".to_string());
        }
        settings.web_server = normalized;
        save_settings(&dir, &settings)?;
        let status = self
            .web_manager
            .build_status(&settings.web_server, &self.sessions, current_token)
            .await;
        self.emit_state_changed("web_changed");
        Ok(status)
    }

    pub async fn create_web_device(
        &self,
        device_name: Option<String>,
    ) -> Result<CreatedWebDeviceResult, String> {
        let _guard = self.op_lock.lock().await;
        let _auth_guard = self.web_auth_lock.lock().await;
        let (_dir, settings, _pool) = self.load_state().await?;
        let (device, device_key) = self.sessions.create_device(device_name).await?;
        let status = self
            .web_manager
            .build_status(&settings.web_server, &self.sessions, None)
            .await;
        self.emit_state_changed("web_changed");
        Ok(CreatedWebDeviceResult {
            device,
            device_key,
            status,
        })
    }

    pub async fn rotate_web_device_key(
        &self,
        device_id: &str,
    ) -> Result<CreatedWebDeviceResult, String> {
        let _guard = self.op_lock.lock().await;
        let _auth_guard = self.web_auth_lock.lock().await;
        let (_dir, settings, _pool) = self.load_state().await?;
        let (device, device_key) = self.sessions.rotate_device_key(device_id).await?;
        let status = self
            .web_manager
            .build_status(&settings.web_server, &self.sessions, None)
            .await;
        self.emit_state_changed("web_changed");
        Ok(CreatedWebDeviceResult {
            device,
            device_key,
            status,
        })
    }

    pub async fn rename_web_device(
        &self,
        device_id: &str,
        device_name: &str,
    ) -> Result<WebServerStatus, String> {
        let _guard = self.op_lock.lock().await;
        let _auth_guard = self.web_auth_lock.lock().await;
        let (_dir, settings, _pool) = self.load_state().await?;
        let found = self.sessions.rename_device(device_id, device_name).await?;
        if !found {
            return Err("未找到该授权设备".to_string());
        }
        let status = self
            .web_manager
            .build_status(&settings.web_server, &self.sessions, None)
            .await;
        self.emit_state_changed("web_changed");
        Ok(status)
    }

    pub async fn revoke_web_device(
        &self,
        device_id: &str,
    ) -> Result<WebServerStatus, String> {
        let _auth_guard = self.web_auth_lock.lock().await;
        self.sessions.revoke_device(device_id).await?;
        self.emit_state_changed("web_changed");
        self.get_web_server_status(None).await
    }

    pub async fn revoke_all_web_devices(&self) -> Result<WebServerStatus, String> {
        let _auth_guard = self.web_auth_lock.lock().await;
        self.sessions.clear_all().await?;
        self.emit_state_changed("web_changed");
        self.get_web_server_status(None).await
    }

    pub async fn auth_status(
        &self,
        bearer_token: Option<&str>,
        remote_ip: &str,
        user_agent: &str,
    ) -> Result<AuthStatusResult, ServiceError> {
        if let Some(tok) = bearer_token.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(auth) = self
                .sessions
                .validate_session_token(tok, remote_ip, user_agent)
                .await
            {
                return Ok(AuthStatusResult {
                    authenticated: true,
                    requires_auth: true,
                    device_name: Some(auth.device_name),
                    device_id: Some(auth.device_id),
                });
            }
            if let Some(auth) = self
                .verify_bearer_device_key(tok, remote_ip, user_agent)
                .await?
            {
                return Ok(AuthStatusResult {
                    authenticated: true,
                    requires_auth: true,
                    device_name: Some(auth.device_name),
                    device_id: Some(auth.device_id),
                });
            }
        }
        Ok(AuthStatusResult {
            authenticated: false,
            requires_auth: true,
            device_name: None,
            device_id: None,
        })
    }

    pub async fn auth_login(
        &self,
        device_key: &str,
        remote_ip: String,
        user_agent: String,
    ) -> Result<AuthLoginResult, ServiceError> {
        let _auth_guard = self.web_auth_lock.lock().await;
        self.sessions.ensure_auth_budget(&remote_ip, false).await?;
        let result = self
            .sessions
            .authenticate_device_key(device_key.trim(), remote_ip.clone(), user_agent, true)
            .await
            .map_err(ServiceError::internal)?;
        match result {
            Some((auth, Some(session_token))) => {
                self.sessions.record_auth_attempt(&remote_ip, false, true).await;
                Ok(AuthLoginResult {
                    session_token,
                    device_id: auth.device_id,
                    device_name: auth.device_name,
                })
            }
            _ => {
                self.sessions.record_auth_attempt(&remote_ip, false, false).await;
                Err(ServiceError::unauthorized("设备授权密钥无效"))
            }
        }
    }

    async fn verify_bearer_device_key(
        &self,
        token: &str,
        remote_ip: &str,
        user_agent: &str,
    ) -> Result<Option<AuthenticatedDevice>, ServiceError> {
        // An expired or revoked browser session token does not count as a key brute-force attempt.
        if is_device_session_token(token) {
            return Ok(None);
        }
        let _auth_guard = self.web_auth_lock.lock().await;
        self.sessions.ensure_auth_budget(remote_ip, false).await?;
        let matched = self
            .sessions
            .authenticate_device_key(token, remote_ip.to_string(), user_agent.to_string(), false)
            .await
            .map_err(ServiceError::internal)?;
        self.sessions
            .record_auth_attempt(remote_ip, false, matched.is_some())
            .await;
        Ok(matched.map(|(auth, _)| auth))
    }

    pub async fn issue_web_pairing(
        &self,
        source_token: Option<&str>,
        desktop_device_id: Option<&str>,
        target_origin: &str,
    ) -> Result<WebPairingResult, ServiceError> {
        let _auth_guard = self.web_auth_lock.lock().await;
        if let Some(token) = source_token {
            if !self.sessions.has_session(token).await {
                return Err(ServiceError::unauthorized(
                    "请先登录此浏览器，再连接另一个地址",
                ));
            }
        }
        let status = self
            .get_web_server_status(source_token)
            .await
            .map_err(ServiceError::internal)?;
        let target = normalize_web_origin(target_origin)
            .ok_or_else(|| ServiceError::bad_request("请选择此 Hub 提供的访问地址"))?;
        let loopback_alias = status
            .local_url
            .as_ref()
            .map(|_| format!("http://localhost:{}", status.port));
        let advertised = [
            status.local_url.as_deref(),
            status.lan_url.as_deref(),
            loopback_alias.as_deref(),
        ];
        if !status.running
            || !advertised
                .into_iter()
                .flatten()
                .filter_map(normalize_web_origin)
                .any(|origin| origin == target)
        {
            return Err(ServiceError::bad_request("请选择此 Hub 提供的访问地址"));
        }
        let ticket = self
            .sessions
            .issue_pairing(source_token, desktop_device_id, target)
            .await?;
        Ok(WebPairingResult {
            ticket,
            expires_in_seconds: PAIRING_TTL.as_secs(),
        })
    }

    pub(crate) async fn redeem_web_pairing(
        &self,
        ticket: &str,
        origin: &str,
        remote_ip: String,
        user_agent: String,
    ) -> Result<AuthLoginResult, ServiceError> {
        let _auth_guard = self.web_auth_lock.lock().await;
        self.sessions.ensure_auth_budget(&remote_ip, true).await?;
        let result = self
            .sessions
            .redeem_pairing(ticket, origin, remote_ip.clone(), user_agent)
            .await;
        if result.is_ok() || matches!(&result, Err((401, _))) {
            self.sessions
                .record_auth_attempt(&remote_ip, true, result.is_ok())
                .await;
        }
        let (auth, session_token) = result?;
        Ok(AuthLoginResult {
            session_token,
            device_id: auth.device_id,
            device_name: auth.device_name,
        })
    }

    pub async fn auth_logout(&self, bearer_token: Option<&str>) -> Result<bool, String> {
        if let Some(tok) = bearer_token.map(str::trim).filter(|s| !s.is_empty()) {
            self.sessions.logout_by_token(tok).await
        } else {
            Ok(false)
        }
    }

    pub async fn validate_http_auth(
        &self,
        bearer_token: Option<&str>,
        remote_ip: &str,
        user_agent: &str,
    ) -> Result<Option<String>, ServiceError> {
        let Some(tok) = bearer_token.map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(ServiceError::unauthorized(
                "未授权：请先使用设备授权密钥解锁",
            ));
        };
        if self
            .sessions
            .validate_session_token(tok, remote_ip, user_agent)
            .await
            .is_some()
        {
            return Ok(Some(tok.to_string()));
        }
        if self
            .verify_bearer_device_key(tok, remote_ip, user_agent)
            .await?
            .is_some()
        {
            return Ok(Some(tok.to_string()));
        }
        Err(ServiceError::unauthorized(
            "设备会话已失效或已被吊销，请重新解锁",
        ))
    }
}
