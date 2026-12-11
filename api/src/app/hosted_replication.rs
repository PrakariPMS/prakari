use axum::Json;
use axum::extract::State;
use axum::routing::get;
use prakari::commands::{self, CommandError, ReadTarget};
use prakari::permissions::{Access, Permission};

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, map_common_command_error,
};
use crate::hosted_replication;
use crate::payload::HostedReplicationStatusPayload;

const HOSTED_REPLICATION_STATUS: &str = "hosted_replication_status";

const SECURITY_ADMIN: Access<'static> = Access {
    permission: Permission::SecurityAdmin,
    office_id: None,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new().route(
        "/hosted/replication-status",
        get(read_hosted_replication_status),
    )
}

async fn read_hosted_replication_status(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<HostedReplicationStatusPayload>, ApiError> {
    app.run_read(caller, |db, reader| {
        commands::authorize_read(
            db,
            reader,
            HOSTED_REPLICATION_STATUS,
            SECURITY_ADMIN,
            ReadTarget::Query,
        )
        .map_err(hosted_replication_failure)
    })
    .await?;
    let payload = match &app.hosted_replication {
        Some(monitor) => monitor.status_payload(),
        None => hosted_replication::disabled_status_payload(),
    };
    Ok(Json(payload))
}

fn hosted_replication_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Unexpected, ApiError::internal)
}
