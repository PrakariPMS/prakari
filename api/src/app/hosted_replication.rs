use axum::Json;
use axum::extract::State;
use prakari::commands::{self, CommandError, ReadTarget, Reader};
use prakari::permissions::{Access, Permission};

use super::{ApiError, AppState, Authenticated};
use crate::hosted_replication;
use crate::payload::HostedReplicationStatusPayload;

const HOSTED_REPLICATION_STATUS: &str = "hosted_replication_status";

const SECURITY_ADMIN: Access<'static> = Access {
    permission: Permission::SecurityAdmin,
    office_id: None,
};

pub(super) async fn read_hosted_replication_status(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<HostedReplicationStatusPayload>, ApiError> {
    app.store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            commands::authorize_read(
                db,
                &reader,
                HOSTED_REPLICATION_STATUS,
                SECURITY_ADMIN,
                ReadTarget::Query,
            )
            .map_err(hosted_replication_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    let payload = match &app.hosted_replication {
        Some(monitor) => monitor.status_payload(),
        None => hosted_replication::disabled_status_payload(),
    };
    Ok(Json(payload))
}

fn hosted_replication_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        other => ApiError::internal(other),
    }
}
