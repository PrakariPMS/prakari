use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};

use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::payload::ErrorPayload;

#[derive(Clone, Default)]
pub struct PeerOverride {
    address: Arc<Mutex<Option<IpAddr>>>,
}

impl PeerOverride {
    pub fn get(&self) -> Option<IpAddr> {
        *self.address.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set(&self, address: Option<IpAddr>) {
        *self.address.lock().unwrap_or_else(PoisonError::into_inner) = address;
    }

    fn snapshot(&self) -> PeerSnapshot {
        PeerSnapshot {
            address: self.get().map(|ip| ip.to_canonical().to_string()),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeerCommand {
    pub address: Option<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct PeerSnapshot {
    pub address: Option<String>,
}

pub fn mount(app: Router, peer: PeerOverride) -> Router {
    let routes = Router::new()
        .route("/api/test/peer", get(read_peer).post(update_peer))
        .with_state(peer);
    app.merge(routes)
}

async fn read_peer(State(peer): State<PeerOverride>) -> Json<PeerSnapshot> {
    Json(peer.snapshot())
}

async fn update_peer(
    State(peer): State<PeerOverride>,
    body: Result<Json<PeerCommand>, JsonRejection>,
) -> Response {
    let Json(command) = match body {
        Ok(parsed) => parsed,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(ErrorPayload {
                    error: "invalid_peer".to_string(),
                    message: Some("invalid peer command".to_string()),
                }),
            )
                .into_response();
        }
    };
    let parsed = match command.address {
        None => None,
        Some(text) => match text.parse::<IpAddr>() {
            Ok(ip) => Some(ip.to_canonical()),
            Err(_) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(ErrorPayload {
                        error: "invalid_peer".to_string(),
                        message: Some(format!("invalid IP address: {text}")),
                    }),
                )
                    .into_response();
            }
        },
    };
    peer.set(parsed);
    Json(peer.snapshot()).into_response()
}
