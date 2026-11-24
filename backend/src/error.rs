use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

/// 统一业务错误: {"code":"UNAUTHORIZED|FORBIDDEN|NOT_FOUND|BAD_REQUEST|CONFLICT|TOO_MANY_REQUESTS|SERVER_ERROR","message":"中文消息"}
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    Unauthorized(String),
    #[error("{0}")]
    Forbidden(String),
    #[error("当前用户没有该操作权限")]
    OperationDenied,
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Conflict(String),
    /// Keep the existing HTTP 409/CONFLICT wire contract while conservatively
    /// retaining an operation lease until an unknown release result is reconciled.
    #[error("{0}")]
    ReleaseResultUnknown(String),
    /// Bounded authorization or dependency work could not prove a fresh result.
    #[error("授权服务暂不可用，请稍后重试")]
    Unavailable,
    /// 429 限流, 携带 Retry-After 秒数
    #[error("请求过于频繁，请稍后再试")]
    RateLimited(u64),
    #[error(transparent)]
    Server(#[from] anyhow::Error),
}

impl AppError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        AppError::BadRequest(msg.into())
    }
    pub fn unauthorized(msg: impl Into<String>) -> Self {
        AppError::Unauthorized(msg.into())
    }
    pub fn forbidden(msg: impl Into<String>) -> Self {
        AppError::Forbidden(msg.into())
    }
    pub fn not_found(msg: impl Into<String>) -> Self {
        AppError::NotFound(msg.into())
    }
    pub fn conflict(msg: impl Into<String>) -> Self {
        AppError::Conflict(msg.into())
    }
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        if matches!(
            e,
            sqlx::Error::PoolTimedOut
                | sqlx::Error::PoolClosed
                | sqlx::Error::Io(_)
                | sqlx::Error::Tls(_)
                | sqlx::Error::WorkerCrashed
        ) {
            return AppError::Unavailable;
        }
        if let sqlx::Error::Database(ref db) = e {
            if db.constraint() == Some("membership_relation_capacity") {
                return AppError::BadRequest("该变更会使组织成员的有效关联超过8条".into());
            }
            if db.code().is_some_and(|code| {
                code.starts_with("08")
                    || matches!(
                        code.as_ref(),
                        "57014"
                            | "55P03"
                            | "57P01"
                            | "57P02"
                            | "57P03"
                            | "53300"
                            | "53400"
                            | "58030"
                    )
            }) {
                return AppError::Unavailable;
            }
            if db.code().as_deref() == Some("23505") {
                return AppError::Conflict(
                    match db.constraint() {
                        Some("idx_users_login_phone") => "电话号码已被占用",
                        Some("idx_users_login_email") => "邮箱已被占用",
                        Some("users_username_key") => "用户名已被占用",
                        _ => "数据已存在, 请检查编码/名称等唯一性字段",
                    }
                    .into(),
                );
            }
            if db.code().as_deref() == Some("23503") {
                return AppError::BadRequest("存在关联数据, 无法完成该操作".into());
            }
        }
        AppError::Server(anyhow::Error::new(e))
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        // 429 限流需附带 Retry-After 头, 单独构造
        if let AppError::RateLimited(retry_after) = &self {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, retry_after.to_string())],
                Json(json!({"code": "TOO_MANY_REQUESTS", "message": "请求过于频繁，请稍后再试"})),
            )
                .into_response();
        }
        let (status, code) = match &self {
            AppError::Unauthorized(_) => (StatusCode::UNAUTHORIZED, "UNAUTHORIZED"),
            AppError::Forbidden(_) => (StatusCode::FORBIDDEN, "FORBIDDEN"),
            AppError::OperationDenied => (StatusCode::FORBIDDEN, "OPERATION_DENIED"),
            AppError::NotFound(_) => (StatusCode::NOT_FOUND, "NOT_FOUND"),
            AppError::BadRequest(_) => (StatusCode::BAD_REQUEST, "BAD_REQUEST"),
            AppError::Conflict(_) => (StatusCode::CONFLICT, "CONFLICT"),
            AppError::ReleaseResultUnknown(_) => (StatusCode::CONFLICT, "CONFLICT"),
            AppError::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "SERVICE_UNAVAILABLE"),
            AppError::RateLimited(_) => (StatusCode::TOO_MANY_REQUESTS, "TOO_MANY_REQUESTS"),
            AppError::Server(_) => (StatusCode::INTERNAL_SERVER_ERROR, "SERVER_ERROR"),
        };
        let message = match &self {
            AppError::Server(_) => {
                tracing::error!(debug_error=?&self,event = "server_error", code = "SERVER_ERROR",
                    request_id = ?crate::observability::request_id());
                "服务器内部错误，请凭请求编号联系管理员".to_string()
            }
            other => other.to_string(),
        };
        (status, Json(json!({"code": code, "message": message}))).into_response()
    }
}

#[allow(dead_code)]
pub type ApiResult<T> = Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_authority_is_not_reported_as_an_authentication_failure() {
        for error in [
            sqlx::Error::PoolClosed,
            sqlx::Error::PoolTimedOut,
            sqlx::Error::Io(std::io::Error::from(std::io::ErrorKind::ConnectionReset)),
            sqlx::Error::WorkerCrashed,
        ] {
            let error = AppError::from(error);
            assert!(matches!(error, AppError::Unavailable));
            assert_eq!(
                error.into_response().status(),
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
        assert_eq!(
            AppError::unauthorized("revoked credential")
                .into_response()
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
}
